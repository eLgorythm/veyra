//! HTTP(S) client: `hyper` + `rustls` with `webpki-roots`.
//!
//! TLS verification is ALWAYS on. There is no flag, config field, or
//! code path that disables it — grep this crate for `danger_`: it
//! must return zero matches.
//!
//! The client is synchronous from the outside (`HttpClient::fetch`
//! blocks on an owned tokio current-thread runtime, built once).
//! Redirects, cookies and the cache are applied inside `fetch`.
//! The transport is a trait so tests can inject canned responses
//! without a socket.

use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use crate::cookies::{CookieInput, CookieView};
use veyra_core::{CredentialsMode, VEYRA_USER_AGENT, VeyraUrl};

/// M220 A200-M11: content codings this client can decode.
pub const ACCEPT_ENCODING: &str = "gzip, deflate";

/// M220 A200-M11: decode a `Content-Encoding: gzip|deflate`
/// body (codings applied in reverse order), bounded by `limit`
/// decompressed bytes (zip-bomb guard). On success the
/// `content-encoding`/`content-length` headers are removed —
/// they no longer describe the body. An unknown coding is an
/// honest error, never silently passed through as garbage.
#[cfg(feature = "network")]
fn decode_content_encoding(
    headers: &mut Vec<(String, String)>,
    body: Vec<u8>,
    limit: usize,
) -> Result<Vec<u8>, NetError> {
    use std::io::Read;
    let codings: Vec<String> = headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("content-encoding"))
        .flat_map(|(_, v)| {
            v.split(',')
                .map(|c| c.trim().to_ascii_lowercase())
                .collect::<Vec<_>>()
        })
        .filter(|c| !c.is_empty() && c != "identity")
        .collect();
    if codings.is_empty() {
        return Ok(body);
    }
    let mut current = body;
    for coding in codings.iter().rev() {
        let mut out = Vec::new();
        let read_result = match coding.as_str() {
            "gzip" | "x-gzip" => flate2::read::GzDecoder::new(&current[..])
                .take(limit as u64 + 1)
                .read_to_end(&mut out),
            "deflate" => flate2::read::ZlibDecoder::new(&current[..])
                .take(limit as u64 + 1)
                .read_to_end(&mut out),
            other => {
                return Err(NetError::Io(format!(
                    "unsupported content-encoding: {other}"
                )))
            }
        };
        read_result.map_err(|e| {
            NetError::Io(format!("content-encoding {coding} decode failed: {e}"))
        })?;
        if out.len() > limit {
            return Err(NetError::BodyTooLarge { limit });
        }
        current = out;
    }
    headers.retain(|(k, _)| {
        !k.eq_ignore_ascii_case("content-encoding")
            && !k.eq_ignore_ascii_case("content-length")
    });
    Ok(current)
}

/// Client configuration. All limits are enforced; none of them can
/// disable TLS verification (there is no such option).
#[derive(Debug, Clone)]
pub struct NetConfig {
    pub connect_timeout: Duration,
    pub total_timeout: Duration,
    pub max_redirects: usize,
    pub max_body_bytes: usize,
    pub user_agent: String,
    pub cache_max_entries: usize,
    pub cache_max_bytes: usize,
}

impl Default for NetConfig {
    fn default() -> Self {
        NetConfig {
            connect_timeout: Duration::from_secs(10),
            total_timeout: Duration::from_secs(30),
            // M220 A200-M6: Fetch-standard redirect cap (20);
            // body cap sized for real bundles/documents.
            max_redirects: 20,
            max_body_bytes: 32 * 1024 * 1024,
            user_agent: VEYRA_USER_AGENT.to_string(),
            cache_max_entries: 100,
            cache_max_bytes: 20 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetError {
    InvalidUrl(String),
    UnsupportedScheme(String),
    Dns(String),
    Connect(String),
    Tls(String),
    Timeout,
    TooManyRedirects,
    RedirectDowngrade { from: String, to: String },
    /// M144 item 3: Fetch §4.5 steps 9–10 — a `cors`-mode
    /// request must not follow a redirect to a URL that
    /// includes credentials (a username or password in the
    /// `Location` URL). The raw `Location` string carries the
    /// userinfo; `VeyraUrl` strips it on resolve, so the check
    /// runs on the raw string in `fetch_async`. Carries the
    /// raw `Location` value for the error message.
    CredentialedRedirect { location: String },
    BodyTooLarge { limit: usize },
    HttpStatus(u16),
    Io(String),
    /// The request was aborted by an interceptor (M50:
    /// `Fetch.failRequest` with `errorReason: "Aborted"`). Maps to
    /// Chrome's real `net::ERR_ABORTED` — never folded into
    /// `ERR_FAILED`, so the driver reports the abort distinctly.
    Aborted,
    /// M201 ANTRE-1: blocked by a security policy (mixed
    /// content H4 / Private Network Access H10). The string
    /// names the policy; never a transport failure.
    Blocked(String),
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NetError::InvalidUrl(d) => write!(f, "invalid URL: {d}"),
            NetError::UnsupportedScheme(s) => write!(f, "unsupported URL scheme: {s}"),
            NetError::Dns(d) => write!(f, "DNS lookup failed: {d}"),
            NetError::Connect(d) => write!(f, "connection failed: {d}"),
            NetError::Tls(d) => write!(f, "TLS error: {d}"),
            NetError::Timeout => write!(f, "request timed out"),
            NetError::TooManyRedirects => write!(f, "too many redirects"),
            NetError::RedirectDowngrade { from, to } => {
                write!(f, "redirect would downgrade https to http: {from} -> {to}")
            }
            NetError::CredentialedRedirect { location } => write!(
                f,
                "redirect to a URL with embedded credentials is blocked: {location}"
            ),
            NetError::BodyTooLarge { limit } => {
                write!(f, "response body exceeds the {limit} byte limit")
            }
            NetError::HttpStatus(s) => write!(f, "HTTP status {s}"),
            NetError::Io(d) => write!(f, "I/O error: {d}"),
            NetError::Aborted => write!(f, "request aborted"),
            NetError::Blocked(d) => write!(f, "blocked by security policy: {d}"),
        }
    }
}

impl std::error::Error for NetError {}

/// One followed redirect hop (M39): the URL that answered with a
/// 3xx, its status, the raw `Location` value, and the response
/// headers of that hop (kept so the engine can emit an honest
/// `redirectResponse` — Chrome's includes the hop's headers;
/// an empty object would be fabricated). Recorded in
/// `HttpResponse.redirects`, in follow order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedirectHop {
    pub url: String,
    pub status: u16,
    pub location: Option<String>,
    pub headers: Vec<(String, String)>,
    /// The HTTP version of the hop's response (`"http/1.1"` /
    /// `"http/2"`) — read off the hyper response at fetch time
    /// (M59); a hop's `responseStarted` reports its own version.
    pub version: String,
}

/// Format a hyper `Version` the way the BiDi `protocol` field
/// wants it (`"http/1.1"` / `"http/2"`). The `Debug` form is
/// `"HTTP/1.1"` / `"HTTP/2"` — lowercased, it is the wire
/// version with no mapping table to drift (M59). Network-only:
/// the `http` crate is an optional dependency behind the
/// `network` feature, and the sole caller sits in the
/// `#[cfg(feature = "network")]` region below — without this
/// gate the true-no-default build fails with E0433.
#[cfg(feature = "network")]
fn version_string(version: http::Version) -> String {
    format!("{version:?}").to_ascii_lowercase()
}

/// Map a `NetError` to the Chrome `net::ERR_*` string the CDP
/// `Network.loadingFailed` event carries as `errorText` (M39).
/// Verified against the driver (playwright-core 1.65.0):
/// `CRNetworkManager._onLoadingFailed` stores `errorText`
/// verbatim as the request's failure text
/// (`request.failure().errorText`), and `page.goto` surfaces it
/// in the navigation-abort error — so the string must be a real
/// Chrome net-error name, never a Veyra-internal message.
/// `Connect` refines on the I/O message (`refused` /
/// `reset`); anything else falls back to `ERR_FAILED`, the
/// plan's default. `TooManyRedirects` maps to Chrome's real
/// `ERR_TOO_MANY_REDIRECTS` (the plan's table does not list it;
/// the Chrome name is more honest than the default).
pub fn net_error_text(err: &NetError) -> &'static str {
    match err {
        NetError::Dns(_) => "net::ERR_NAME_NOT_RESOLVED",
        NetError::Tls(_) => "net::ERR_CERT_AUTHORITY_INVALID",
        NetError::Connect(msg) => {
            if msg.contains("refused") {
                "net::ERR_CONNECTION_REFUSED"
            } else if msg.contains("reset") {
                "net::ERR_CONNECTION_RESET"
            } else {
                "net::ERR_FAILED"
            }
        }
        NetError::Timeout => "net::ERR_TIMED_OUT",
        NetError::TooManyRedirects => "net::ERR_TOO_MANY_REDIRECTS",
        NetError::Aborted => "net::ERR_ABORTED",
        NetError::Blocked(_) => "net::ERR_BLOCKED_BY_CLIENT",
        NetError::RedirectDowngrade { .. } => "net::ERR_FAILED",
        // M144 item 3: a refused redirect is a failed fetch, not
        // a transport error — Chrome has no dedicated name for a
        // credentialed-redirect refusal, so the honest default.
        NetError::CredentialedRedirect { .. } => "net::ERR_FAILED",
        NetError::BodyTooLarge { .. } => "net::ERR_FAILED",
        NetError::HttpStatus(_) => "net::ERR_FAILED",
        NetError::InvalidUrl(_) => "net::ERR_FAILED",
        NetError::UnsupportedScheme(_) => "net::ERR_FAILED",
        NetError::Io(msg) => {
            if msg.contains("refused") {
                "net::ERR_CONNECTION_REFUSED"
            } else if msg.contains("reset") {
                "net::ERR_CONNECTION_RESET"
            } else {
                "net::ERR_FAILED"
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    /// Raw headers in received order; lookup is case-insensitive.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub final_url: String,
    pub from_cache: bool,
    /// The HTTP version of the final response (`"http/1.1"` /
    /// `"http/2"`, from the hyper response — never guessed; a
    /// cache hit replays the stored entry's version) (M59).
    pub version: String,
    /// Redirect hops followed to reach `final_url`, in follow
    /// order (M39). Empty when no redirect was followed (direct
    /// fetch, cache hit, or 304). The final response itself is
    /// NOT in this list — it is `status`/`headers`/`body`.
    pub redirects: Vec<RedirectHop>,
}

impl HttpResponse {
    /// Synthetic response (M50): a `Fetch.fulfillRequest` body
    /// presented as if fetched — no redirect hops, `from_cache`
    /// false. The content-type comes from the given headers (the
    /// loader's MIME gate reads it the same way it reads a real
    /// response's), so a fulfilled body is data, not a bypass.
    pub fn synthetic(
        url: &str,
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    ) -> Self {
        HttpResponse {
            status,
            headers,
            body,
            final_url: url.to_string(),
            from_cache: false,
            // No transport produced this response (M50 fulfill):
            // there is no negotiated version to report. The
            // fulfilled response is presented as HTTP/1.1 by
            // convention — the only fabricated version in the
            // codebase, confined to this path (M59).
            version: "http/1.1".to_string(),
            redirects: Vec::new(),
        }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Media type without parameters (`text/html; charset=utf-8` →
    /// `text/html`), lowercased.
    /// The MIME essence of a `Content-Type` header value: the
    /// part before the first `;`, trimmed, lowercased
    /// (M138: extracted from `content_type()` so the CORS
    /// safelist check in `veyra-js` reuses the exact same
    /// parser the MIME gate already uses — one parser, not
    /// two).
    pub fn content_type_essence(value: &str) -> String {
        value
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase()
    }

    pub fn content_type(&self) -> Option<String> {
        self.header("content-type")
            .map(|ct| Self::content_type_essence(ct))
    }

    pub fn text(&self) -> Result<String, std::string::FromUtf8Error> {
        String::from_utf8(self.body.clone())
    }

    pub fn text_lossy(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Decode the body per the charset rules (M147): BOM >
    /// `Content-Type` charset > `<meta charset>` prescan
    /// (text/html only) > valid UTF-8, else windows-1252.
    /// The document path uses this; `text_lossy` stays the
    /// raw lossy form for callers that do not want decoding.
    pub fn text_decoded(&self) -> String {
        let essence = self.content_type().unwrap_or_default();
        let sniff = essence == "text/html" || essence.is_empty();
        crate::decode::decode_body(&self.body, self.header("content-type"), sniff)
    }
}

/// M201 ANTRE-1: what kind of request this is, for the
/// security policies in `fetch_async` (mixed content H4,
/// SameSite H5, Private Network Access H10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RequestKind {
    /// No initiator context (user/CDP navigation, internal):
    /// policies that need an initiator do not fire.
    #[default]
    Unknown,
    /// Top-level navigation initiated by a page (anchor, form,
    /// location). SameSite=Lax safe-method exception applies.
    TopNavigation,
    /// Frame document navigation.
    FrameNavigation,
    /// Subresource (script/style/image/module/worker script).
    Subresource,
    /// fetch()/XHR from a document.
    Fetch,
}

/// M201 ANTRE-1: initiator context threaded to the client so
/// H4/H5/H10 can be enforced at the single egress. `initiator`
/// is the initiating document URL; `top_level` is the top
/// document URL when known (SameSite site-for-cookies).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct RequestContext {
    pub initiator: Option<String>,
    pub top_level: Option<String>,
    pub kind: RequestKind,
    /// M201 H3: initiator document's Referrer-Policy.
    pub referrer_policy: Option<String>,
}

impl RequestContext {
    pub fn new(initiator: Option<String>, kind: RequestKind) -> Self {
        RequestContext { initiator, top_level: None, kind, referrer_policy: None }
    }

    /// M202 H5: attach the top-level document URL — the
    /// SameSite site-for-cookies. Without it the client falls
    /// back to the initiator, which is wrong for a cross-site
    /// iframe (its requests are third-party even when the
    /// frame itself is same-site with the target).
    pub fn with_top_level(mut self, top_level: Option<String>) -> Self {
        self.top_level = top_level;
        self
    }
}

/// M202 H5: multi-label public suffixes known to the engine.
/// This is NOT the full Public Suffix List (no PSL dependency
/// in the tree) — it is the cookie jar's M200 list, expanded
/// with the common second-level suffixes (co.id/co.uk style)
/// and the big private suffixes (github.io style, where each
/// tenant is its own site). One list, two consumers: cookie
/// `Domain` validation (`cookies::is_public_suffix`) and
/// registrable-site computation (`site_of_host`). A suffix
/// missing here degrades to the two-label approximation —
/// stricter for SameSite (more cross-site), never looser.
pub(crate) const PUBLIC_SUFFIXES: &[&str] = &[
    // United Kingdom / Ireland
    "co.uk", "org.uk", "ac.uk", "gov.uk", "me.uk", "net.uk",
    "sch.uk", "nhs.uk", "police.uk", "ltd.uk", "plc.uk",
    "co.ie",
    // Indonesia
    "co.id", "or.id", "ac.id", "sch.id", "go.id", "mil.id",
    "net.id", "web.id", "my.id", "biz.id", "desa.id",
    // Japan / Korea / Taiwan / Hong Kong / Singapore / China
    "co.jp", "or.jp", "ac.jp", "go.jp", "ne.jp", "ad.jp",
    "co.kr", "or.kr", "ac.kr", "go.kr", "ne.kr",
    "com.tw", "org.tw", "edu.tw", "gov.tw", "net.tw",
    "com.hk", "org.hk", "edu.hk", "gov.hk", "net.hk",
    "com.sg", "org.sg", "edu.sg", "gov.sg", "net.sg",
    "com.cn", "org.cn", "edu.cn", "gov.cn", "net.cn",
    "com.my", "org.my", "edu.my", "gov.my", "net.my",
    "co.th", "ac.th", "go.th", "or.th", "net.th",
    "com.vn", "edu.vn", "gov.vn", "net.vn", "org.vn",
    "com.ph", "edu.ph", "gov.ph", "net.ph", "org.ph",
    "co.in", "com.in", "org.in", "ac.in", "gov.in", "net.in",
    "firm.in", "ind.in", "gen.in",
    "com.pk", "org.pk", "edu.pk", "gov.pk", "net.pk",
    "com.bd", "org.bd", "edu.bd", "gov.bd", "net.bd",
    "com.np", "org.np", "edu.np", "gov.np", "net.np",
    "com.lk", "org.lk", "edu.lk", "gov.lk", "net.lk",
    // Australia / New Zealand
    "com.au", "net.au", "org.au", "edu.au", "gov.au",
    "asn.au", "id.au",
    "co.nz", "org.nz", "ac.nz", "govt.nz", "net.nz",
    "school.nz", "geek.nz", "gen.nz",
    // Americas
    "com.br", "org.br", "edu.br", "gov.br", "net.br",
    "com.mx", "org.mx", "edu.mx", "gob.mx", "net.mx",
    "com.ar", "org.ar", "edu.ar", "gob.ar", "net.ar",
    "com.co", "org.co", "edu.co", "gov.co", "net.co",
    "com.pe", "org.pe", "edu.pe", "gob.pe", "net.pe",
    "com.ve", "org.ve", "edu.ve", "gob.ve", "net.ve",
    "com.cl", "gob.cl", "gov.cl",
    "com.ec", "org.ec", "edu.ec", "gob.ec", "net.ec",
    "com.py", "org.py", "edu.py", "gov.py", "net.py",
    "com.uy", "org.uy", "edu.uy", "gub.uy", "net.uy",
    "com.bo", "org.bo", "edu.bo", "gob.bo", "net.bo",
    "com.gt", "org.gt", "edu.gt", "gob.gt", "net.gt",
    "com.cu", "org.cu", "edu.cu", "gov.cu", "net.cu",
    "com.do", "org.do", "edu.do", "gob.do", "net.do",
    "com.pa", "org.pa", "edu.pa", "gob.pa", "net.pa",
    "com.cr", "org.cr", "edu.cr", "go.cr", "net.cr",
    "com.sv", "org.sv", "edu.sv", "gob.sv", "net.sv",
    "com.ni", "org.ni", "edu.ni", "gob.ni", "net.ni",
    "com.hn", "org.hn", "edu.hn", "gob.hn", "net.hn",
    "gc.ca",
    // Europe / Middle East / Africa
    "co.za", "org.za", "ac.za", "gov.za", "net.za",
    "com.tr", "org.tr", "edu.tr", "gov.tr", "net.tr",
    "com.pl", "org.pl", "edu.pl", "gov.pl", "net.pl",
    "com.ru", "org.ru", "net.ru", "ac.ru",
    "com.ua", "org.ua", "edu.ua", "gov.ua", "net.ua",
    "co.il", "org.il", "ac.il", "gov.il", "net.il",
    "com.eg", "org.eg", "edu.eg", "gov.eg", "net.eg",
    "com.sa", "org.sa", "edu.sa", "gov.sa", "net.sa",
    "com.ae", "org.ae", "ac.ae", "gov.ae", "net.ae",
    "com.qa", "org.qa", "edu.qa", "gov.qa", "net.qa",
    "com.kw", "org.kw", "edu.kw", "gov.kw", "net.kw",
    "com.ng", "org.ng", "edu.ng", "gov.ng", "net.ng",
    "co.ke", "or.ke", "ac.ke", "go.ke", "ne.ke",
    "com.gh", "org.gh", "edu.gh", "gov.gh", "net.gh",
    "co.tz", "or.tz", "ac.tz", "go.tz", "ne.tz",
    "co.ug", "or.ug", "ac.ug", "go.ug", "ne.ug",
    "com.et", "org.et", "edu.et", "gov.et", "net.et",
    "com.ma", "org.ma", "edu.ma", "gov.ma", "net.ma",
    "com.dz", "org.dz", "edu.dz", "gov.dz", "net.dz",
    "com.tn", "org.tn", "edu.tn", "gov.tn", "net.tn",
    "org.es", "gob.es", "com.es", "nom.es",
    "org.pt", "com.pt", "edu.pt", "gov.pt", "net.pt",
    "gov.it", "edu.it",
    "gouv.fr",
    "ac.be",
    "ac.at", "co.at", "or.at",
    "ac.ch",
    "ac.gr", "com.gr", "org.gr", "edu.gr", "gov.gr", "net.gr",
    "com.ro", "org.ro", "edu.ro", "gov.ro", "net.ro",
    "com.hr", "org.hr", "edu.hr", "gov.hr", "net.hr",
    "co.rs", "org.rs", "edu.rs", "gov.rs", "net.rs",
    "com.bg", "org.bg", "edu.bg", "gov.bg", "net.bg",
    "com.sk", "org.sk", "edu.sk", "gov.sk", "net.sk",
    "com.hu", "org.hu", "edu.hu", "gov.hu", "net.hu",
    // Private suffixes (PSL private section): each tenant
    // subdomain is a separate site.
    "github.io", "gitlab.io", "githubusercontent.com",
    "herokuapp.com", "netlify.app", "vercel.app",
    "pages.dev", "workers.dev", "r2.dev",
    "blogspot.com", "wordpress.com", "tumblr.com",
    "s3.amazonaws.com", "amazonaws.com",
    "azurewebsites.net", "cloudfront.net",
    "firebaseapp.com", "web.app",
    "appspot.com", "storage.googleapis.com",
    "bitbucket.io", "sourceforge.io",
    "repl.co", "replit.dev", "glitch.me",
    "ngrok.io", "ngrok-free.app", "trycloudflare.com",
    "fly.dev", "railway.app", "render.com",
    "deno.dev", "supabase.co", "onrender.com",
];

/// Is `domain` (lowercase, no leading dot) a public suffix?
/// Single labels always are; multi-label ones consult
/// `PUBLIC_SUFFIXES`.
pub(crate) fn is_public_suffix(domain: &str) -> bool {
    !domain.contains('.') || PUBLIC_SUFFIXES.contains(&domain)
}

/// Registrable site of a host (M201, PSL-aware since M202):
/// the public suffix plus one label. IPs, localhost and
/// single labels are their own site. `a.example.co.id` and
/// `b.example.co.id` are the same site (`example.co.id`);
/// `a.co.id` and `b.co.id` are NOT (the M201 two-label
/// approximation called both `co.id` — same-site, the loose
/// direction). Unknown suffixes fall back to last-two-labels.
pub fn site_of_host(host: &str) -> String {
    let host = host
        .trim_matches(|c| c == '[' || c == ']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host.parse::<std::net::IpAddr>().is_ok() || !host.contains('.') {
        return host;
    }
    let labels: Vec<&str> = host.split('.').collect();
    // Longest known public suffix that is a proper suffix of
    // the host (at least one registrable label in front).
    for take in (2..labels.len()).rev() {
        let suffix = labels[labels.len() - take..].join(".");
        if PUBLIC_SUFFIXES.contains(&suffix.as_str()) {
            return labels[labels.len() - take - 1..].join(".");
        }
    }
    labels[labels.len() - 2..].join(".")
}

/// M202 H10: the Private Network Access address space of an
/// IP / host (PNA spec: public < private < loopback, ordered
/// by "how private"). A request whose target space is MORE
/// private than its initiator's is a private-network request
/// and needs a PNA preflight opt-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AddressSpace {
    Public = 0,
    Private = 1,
    Loopback = 2,
}

/// Address space of one IP. Non-public ranges count as
/// Private (RFC1918, link-local, CGNAT shared space,
/// unique-local, site-local, unspecified, reserved);
/// IPv4-mapped / NAT64-embedded IPv6 classify by the
/// embedded IPv4 — `::ffff:127.0.0.1` must not launder a
/// loopback target into a public one.
pub fn address_space_of_ip(ip: std::net::IpAddr) -> AddressSpace {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            if v4.is_loopback() {
                AddressSpace::Loopback
            } else if v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || o[0] == 0 // 0.0.0.0/8 "this host"
                || (o[0] == 100 && (64..=127).contains(&o[1])) // CGNAT
                || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24
                || (o[0] == 198 && (o[1] == 18 || o[1] == 19)) // benchmarking
                || o[0] >= 240 // reserved + broadcast
            {
                AddressSpace::Private
            } else {
                AddressSpace::Public
            }
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return AddressSpace::Loopback;
            }
            // IPv4-mapped ::ffff:a.b.c.d and NAT64
            // 64:ff9b::a.b.c.d embed an IPv4 target.
            let seg = v6.segments();
            let embedded: Option<[u8; 4]> = if seg[..5] == [0, 0, 0, 0, 0] && seg[5] == 0xffff {
                Some(v6.octets()[12..].try_into().unwrap())
            } else if seg[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                Some(v6.octets()[12..].try_into().unwrap())
            } else {
                None
            };
            if let Some(o) = embedded {
                return address_space_of_ip(IpAddr::V4(std::net::Ipv4Addr::from(o)));
            }
            if v6.is_unspecified()
                || (seg[0] & 0xfe00) == 0xfc00 // unique-local fc00::/7
                || (seg[0] & 0xffc0) == 0xfe80 // link-local fe80::/10
                || (seg[0] & 0xffc0) == 0xfec0 // site-local fec0::/10
            {
                AddressSpace::Private
            } else {
                AddressSpace::Public
            }
        }
    }
}

/// Address space of a host WITHOUT resolving it: `Some` for
/// literal IPs, `localhost` (loopback) and `*.local` (mDNS,
/// private); `None` for a hostname whose space only DNS
/// knows — the DNS-rebinding case. Callers treat an
/// unresolved INITIATOR hostname as Public (its document was
/// loaded from somewhere; if that somewhere was private, a
/// private target will ask for a preflight it might not
/// strictly need — fail-closed, documented) and resolve a
/// TARGET hostname before connecting.
pub fn address_space_of_host(host: &str) -> Option<AddressSpace> {
    let host = host
        .trim_matches(|c| c == '[' || c == ']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") {
        return Some(AddressSpace::Loopback);
    }
    if host.ends_with(".local") {
        return Some(AddressSpace::Private);
    }
    host.parse::<std::net::IpAddr>().ok().map(address_space_of_ip)
}

/// M201 H10 / M202: is this host private/loopback/link-local
/// by its literal form? Hostnames return false here — use
/// resolution (`fetch_async`'s PNA enforcement) for those.
pub fn is_private_host(host: &str) -> bool {
    address_space_of_host(host).is_some_and(|s| s != AddressSpace::Public)
}

/// M202 H10: does this request kind fall under PNA at all?
/// Subresource / fetch / XHR / frame navigation do. A
/// top-level GET/HEAD navigation does not (the user sees
/// where they land; Chrome exempts it, and automation
/// `goto` to loopback must keep working) — but a top-level
/// form POST to a private target does (invisible CSRF-shaped
/// egress). No initiator (user-typed / automation) never
/// reaches this check.
pub fn pna_applies(kind: RequestKind, method: &str) -> bool {
    match kind {
        RequestKind::TopNavigation => {
            !method.eq_ignore_ascii_case("get")
                && !method.eq_ignore_ascii_case("head")
        }
        _ => true,
    }
}

/// M202 H10 pure decision: given the initiator space and the
/// target's resolved addresses, is a PNA preflight required?
/// Required when ANY address is more private than the
/// initiator (a mixed public+private answer is the classic
/// rebinding shape — fail closed rather than cherry-pick
/// the public address).
pub fn pna_preflight_needed(
    initiator: AddressSpace,
    target_addrs: &[std::net::SocketAddr],
) -> bool {
    target_addrs
        .iter()
        .any(|a| address_space_of_ip(a.ip()) > initiator)
}

/// M201 H4 mixed-content policy for one hop (PNA lives in
/// `fetch_async`'s enforcement since M202 — it needs DNS
/// resolution + a possible preflight, neither of which is a
/// pure check). `initiator` is the parsed initiating
/// document URL, if any.
pub fn check_request_policy(
    initiator: Option<&VeyraUrl>,
    target: &VeyraUrl,
    kind: RequestKind,
    method: &str,
) -> Result<(), NetError> {
    let Some(init) = initiator else { return Ok(()) };
    // H4 mixed content: https initiator -> http target.
    // Top-level navigation initiated by a page to http is
    // allowed by browsers (it is a navigation, not mixed
    // content); a form POST downgrade blocks. Loopback is
    // potentially trustworthy: https -> http loopback is
    // not mixed content in Chrome (PNA still guards a
    // public initiator reaching it).
    let target_loopback =
        address_space_of_host(&target.host) == Some(AddressSpace::Loopback);
    let form_post_downgrade = kind == RequestKind::TopNavigation
        && !method.eq_ignore_ascii_case("get")
        && !method.eq_ignore_ascii_case("head");
    if init.scheme.eq_ignore_ascii_case("https")
        && target.scheme.eq_ignore_ascii_case("http")
        && !target_loopback
        && (form_post_downgrade
            || (kind != RequestKind::TopNavigation
                && kind != RequestKind::Unknown))
    {
        return Err(NetError::Blocked(format!(
            "mixed content: https page may not load {}",
            target.to_display()
        )));
    }
    Ok(())
}

/// M202 H10: the egress constraint for ONE transport send —
/// the most-private address space this send may connect to,
/// plus the DNS answers already validated for it (pinning:
/// the connector must connect to one of these, never
/// re-resolve — that is what closes the TOCTOU window
/// between validation and connect). `pinned` empty = no
/// pre-resolution happened (loopback initiator, literal IP,
/// or no initiator); the connector's resolver then filters
/// its own answers by `max_space` as a backstop, and the
/// connection pool is partitioned by `max_space` so a
/// connection opened for a private context is never reused
/// by a public one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressPolicy {
    pub max_space: AddressSpace,
    pub pinned: Vec<std::net::SocketAddr>,
}

impl Default for EgressPolicy {
    /// Unrestricted (user/automation navigation, internal).
    fn default() -> Self {
        EgressPolicy { max_space: AddressSpace::Loopback, pinned: Vec::new() }
    }
}

/// Synchronous HTTP client. `fetch` applies redirects, cookies and
/// the cache; `fetch_no_cache` skips the cache (cookies still apply).
/// One input to `HttpClient::fetch_many` (M44): the browser
/// context (cookie jar + cache partition) and the absolute URL.
/// M50: `headers` carries per-request extra headers (a
/// `Fetch.continueRequest` override — applied as `fetch_async`'s
/// extra headers, so same-name defaults are replaced) and
/// `use_cache` selects the cache on/off (`Network.setCacheDisabled`
/// sets it false for a tab's requests). Both default to the
/// pre-M50 behaviour (no extra headers, cache on).
/// M65: `method` + `body` carry the request method and body (JS
/// `fetch()` POST). GET keeps `method: "GET"`, `body: None`;
/// non-GET requests never touch the cache (no read, no write, no
/// revalidation — §3.4 of the M65 plan). Dedup keys on the whole
/// struct, so a POST and a GET to the same URL are fetched
/// separately.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FetchRequest {
    pub context: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub use_cache: bool,
    pub method: String,
    pub body: Option<Vec<u8>>,
    /// M142: the M140 credentials channel for this entry (`None`
    /// = today's unconditional behavior — navigation /
    /// subresources). Module fetches carry `Some` (mode from the
    /// `<script crossorigin>` attribute or the importing module,
    /// origin = the document URL): `fetch_async` then applies
    /// the per-hop cookie rule AND sends `Origin` on
    /// cross-origin hops. Part of the dedup key, like the
    /// headers — two entries that differ only in credentials
    /// are fetched separately (they send different cookies).
    pub credentials: Option<FetchCredentials>,
    /// M201 ANTRE-1 initiator context (H4/H5/H10).
    pub req_ctx: RequestContext,
}

impl FetchRequest {
    pub fn new(context: impl Into<String>, url: impl Into<String>) -> Self {
        FetchRequest {
            context: context.into(),
            url: url.into(),
            headers: Vec::new(),
            use_cache: true,
            method: "GET".to_string(),
            body: None,
            credentials: None,
            req_ctx: RequestContext::default(),
        }
    }
}

/// M140: the credentials mode for one fetch — defined in
/// `veyra-core` (`credentials.rs`), re-exported by this crate
/// (`lib.rs`): the `FetchHook` seam in `veyra-js` is UNGATED
/// while `veyra-net` is an optional dependency of `veyra-js`,
/// so the enum must live in a crate both can name without a
/// feature gate. The enforcement (`FetchCredentials`,
/// `cookies_allowed`) stays here. (Deviation from the plan
/// §2.1, which put the enum in this file — same type, same
/// semantics, different home crate.)

/// M140: the credentials decision for one fetch — the mode plus
/// the request's origin (the document URL string; the client
/// parses it once per `fetch_async` call). `None` (no value
/// passed) = today's unconditional behavior (navigation /
/// subresources). M142: `Hash` (the batch dedup keys on the whole
/// `FetchRequest`, so the credentials ride along — two entries
/// that differ only in mode are fetched separately).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FetchCredentials {
    pub mode: CredentialsMode,
    pub origin: String,
}

/// M140: origin equality for the credentials channel — scheme +
/// host + effective port, mirroring `same_origin` in
/// `veyra-js/src/loader.rs:66`.
pub fn same_origin_url(a: &VeyraUrl, b: &VeyraUrl) -> bool {
    a.scheme.eq_ignore_ascii_case(&b.scheme)
        && a.host.eq_ignore_ascii_case(&b.host)
        && a.effective_port() == b.effective_port()
}

/// M145: NAME-only CORS-safelisted request-header predicate
/// (Fetch §2.2.2 — `Accept`, `Accept-Language`,
/// `Content-Language`, `Content-Type`). Step 13 deletes every
/// header whose name is NOT one of these four, regardless of
/// value — so this MUST be name-only. Do NOT reuse
/// `veyra-js/src/cors.rs::is_cors_safelisted_header` (name AND
/// value): it would wrongly strip e.g. `Content-Type:
/// application/json`. Lives in `veyra-net` (not `veyra-js`):
/// the redirect loop that uses it cannot depend on `veyra-js`.
pub fn is_cors_safelisted_header_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("accept")
        || name.eq_ignore_ascii_case("accept-language")
        || name.eq_ignore_ascii_case("content-language")
        || name.eq_ignore_ascii_case("content-type")
}

/// M145: NAME-only request-body-header predicate (Fetch §2.2.2 —
/// `Content-Encoding`, `Content-Language`, `Content-Location`,
/// `Content-Type`). Step 12 deletes these on a 303 (or 301/302 +
/// POST) conversion. `Content-Length` is NOT in the list — hyper
/// derives it from the body.
pub fn is_request_body_header_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("content-encoding")
        || name.eq_ignore_ascii_case("content-language")
        || name.eq_ignore_ascii_case("content-location")
        || name.eq_ignore_ascii_case("content-type")
}

/// M140: the per-hop cookie rule — the ONLY credentials logic in
/// the milestone. Pure, unit-testable with no runtime.
/// `tainted` is the fetch's sticky response-tainting state
/// (Fetch §4.6 step 3 + §4.1 step 12): true once ANY hop up to
/// and including this one was cross-origin with the request
/// origin — once tainted, a `SameOrigin` fetch never re-attaches,
/// even on a hop back to the request origin (live spec §2.4 flip:
/// tainting stays "`cors`" for the whole redirect chain). The
/// helper ALSO checks this hop itself against the request origin,
/// so it stays correct when called with only the prior hops'
/// taint (the caller folds the current hop in before calling).
pub fn cookies_allowed(
    mode: &CredentialsMode,
    hop_url: &VeyraUrl,
    request_origin: Option<&VeyraUrl>,
    tainted: bool,
) -> bool {
    match mode {
        CredentialsMode::Omit => false,
        CredentialsMode::Include => true,
        CredentialsMode::SameOrigin => {
            !tainted
                && request_origin
                    .map_or(false, |origin| same_origin_url(hop_url, origin))
        }
    }
}

/// `fetch_raw` returns the response even for HTTP error statuses
/// (4xx/5xx) instead of mapping them to `NetError::HttpStatus` —
/// the `fetch()` Web API needs the status and body of a 404, not an
/// error. `fetch_with_headers` / `fetch_raw_with_headers` send
/// extra request headers (used by `fetch()`'s `init.headers`); the
/// default implementations ignore the headers and delegate to
/// `fetch` / `fetch_raw` (so `NullClient` and test doubles keep
/// working without changes).
///
/// M42: every fetch method takes the browser `context` first.
/// The cookie jar and the HTTP cache are PER CONTEXT (one jar +
/// one cache per context id, created lazily on first use), so a
/// cookie set in context A is never sent in context B and a body
/// cached under A is never served to B. `cache_stats` /
/// `cookie_count` SUM across contexts (documented); `clear_data`
/// clears ALL contexts.
pub trait HttpClient: Send {
    fn fetch(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError>;
    fn fetch_no_cache(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError>;
    fn fetch_raw(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError>;
    /// Fetch several URLs (M44). Default: sequential `fetch_raw`
    /// calls, in input order — Null/Counting/Stub/Canned stay
    /// correct without changes. Raw semantics: 4xx/5xx are
    /// returned as responses, redirects are followed, the cache
    /// applies. Contract: ONE result per input, in INPUT order;
    /// identical (context, url) pairs are fetched once (the
    /// response is cloned into duplicate slots). `HyperClient`
    /// overrides this with concurrent fetching (cap 6, one
    /// `block_on`). M65: a non-GET method or a body routes to
    /// `fetch_raw_with_method` (the GET path is unchanged).
    fn fetch_many(&mut self, requests: &[FetchRequest]) -> Vec<Result<HttpResponse, NetError>> {
        requests
            .iter()
            .map(|r| {
                let is_get = r.method.eq_ignore_ascii_case("get") && r.body.is_none();
                if is_get {
                    if r.headers.is_empty() {
                        if r.use_cache {
                            self.fetch_raw(&r.context, &r.url)
                        } else {
                            self.fetch_no_cache(&r.context, &r.url)
                        }
                    } else if r.use_cache {
                        self.fetch_raw_with_headers(&r.context, &r.url, &r.headers)
                    } else {
                        self.fetch_raw_with_headers_no_cache(&r.context, &r.url, &r.headers)
                    }
                } else {
                    self.fetch_raw_with_method(
                        &r.context,
                        &r.url,
                        &r.method,
                        &r.headers,
                        r.body.as_deref(),
                        None,
                    )
                }
            })
            .collect()
    }
    /// M201: fetch one `FetchRequest` with its initiator
    /// context (H4/H5/H10). Default ignores the context
    /// (test doubles); the real client enforces it.
    fn fetch_request(&mut self, req: &FetchRequest) -> Result<HttpResponse, NetError> {
        // Cached path always goes through fetch_raw_with_method
        // (the pre-M201 fetch_api contract: method+body reach
        // the client even for GET); its default delegates GET
        // to fetch_raw_with_headers for simple doubles.
        let is_get = req.method.eq_ignore_ascii_case("get") && req.body.is_none();
        if is_get && req.credentials.is_none() && !req.use_cache {
            if req.headers.is_empty() {
                self.fetch_no_cache(&req.context, &req.url)
            } else {
                self.fetch_raw_with_headers_no_cache(&req.context, &req.url, &req.headers)
            }
        } else if req.use_cache {
            self.fetch_raw_with_method(&req.context, &req.url, &req.method, &req.headers, req.body.as_deref(), req.credentials.clone())
        } else {
            self.fetch_raw_with_method_no_cache(&req.context, &req.url, &req.method, &req.headers, req.body.as_deref(), req.credentials.clone())
        }
    }
    /// Fork a second client sharing this one's cookie jars +
    /// HTTP caches (M46 preload): the fork has its own tokio
    /// runtime + connection pool and runs on another thread;
    /// only the shared state is common. Default: unsupported
    /// (the caller skips the preload). The returned
    /// `Box<dyn HttpClient>` is `Send` (the trait requires
    /// it), so the fork may be moved into a spawned thread.
    fn fork(&self) -> Result<Box<dyn HttpClient>, NetError> {
        Err(NetError::Io("fork not supported".to_string()))
    }
    /// M202: does a stored HSTS policy cover `host`? Used to
    /// upgrade ws: -> wss: (the WebSocket path bypasses the
    /// HTTP fetch pipeline where http->https upgrade lives).
    /// Default: no HSTS store (test doubles).
    fn hsts_applies(&self, _host: &str) -> bool {
        false
    }
    fn fetch_with_headers(
        &mut self,
        context: &str,
        url: &str,
        _headers: &[(String, String)],
    ) -> Result<HttpResponse, NetError> {
        self.fetch(context, url)
    }
    fn fetch_raw_with_headers(
        &mut self,
        context: &str,
        url: &str,
        _headers: &[(String, String)],
    ) -> Result<HttpResponse, NetError> {
        self.fetch_raw(context, url)
    }
    /// Raw fetch with extra headers AND the cache bypassed (M50:
    /// a `Fetch.continueRequest` header override on a tab whose
    /// cache is disabled). The default honours the bypass and
    /// drops the headers — only test doubles take this path; the
    /// real client implements the full combination.
    fn fetch_raw_with_headers_no_cache(
        &mut self,
        context: &str,
        url: &str,
        _headers: &[(String, String)],
    ) -> Result<HttpResponse, NetError> {
        self.fetch_no_cache(context, url)
    }
    /// Raw fetch with an explicit method + body (M65: JS
    /// `fetch()` POST). The default honours GET-without-body by
    /// delegating to `fetch_raw_with_headers` and honestly refuses
    /// anything else — test doubles keep working without changes;
    /// only the real client implements the full combination.
    /// M140: `credentials` is IGNORED by the default (no cookie
    /// channel below this trait) — only the real client enforces
    /// it; navigation / subresources pass `None`.
    fn fetch_raw_with_method(
        &mut self,
        context: &str,
        url: &str,
        method: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        credentials: Option<FetchCredentials>,
    ) -> Result<HttpResponse, NetError> {
        let _ = credentials;
        if method.eq_ignore_ascii_case("get") && body.is_none() {
            self.fetch_raw_with_headers(context, url, headers)
        } else {
            Err(NetError::Io(format!(
                "method {method} not supported by this client"
            )))
        }
    }
    /// M68: raw fetch with an explicit method + body AND the
    /// cache bypassed (an auth retry on a cache-disabled tab:
    /// a 401 is never cached, so the retry always hits the
    /// network — but the retried 200 must NOT be cached on
    /// that tab). The default delegates to
    /// `fetch_raw_with_method` — only test doubles take this
    /// path; the real client passes `use_cache=false`.
    fn fetch_raw_with_method_no_cache(
        &mut self,
        context: &str,
        url: &str,
        method: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        credentials: Option<FetchCredentials>,
    ) -> Result<HttpResponse, NetError> {
        self.fetch_raw_with_method(context, url, method, headers, body, credentials)
    }
    fn config(&self) -> &NetConfig;
    fn cache_stats(&self) -> (usize, usize);
    fn cookie_count(&self) -> usize;
    /// Clear the cache and the cookie jar (used by
    /// `Engine::clear_data`). Default: no-op.
    fn clear_data(&mut self) {}
    /// Clear ONE context's HTTP cache only (M50:
    /// `Network.clearBrowserCache`). Cookies are untouched (that
    /// is `clear_cookies_for_context`). Default: no-op.
    fn clear_cache_for_context(&mut self, _context: &str) {}
    /// All non-expired cookies of one context (M42). Default:
    /// none (a client with no network has no cookies).
    fn cookies_for_context(&self, _context: &str) -> Vec<CookieView> {
        Vec::new()
    }
    /// M220 A200-M7: `Cookie` header value for a WebSocket
    /// handshake to `ws_url` from document `doc_url`
    /// (SameSite evaluated against the document host).
    /// Default: none.
    fn cookie_header_for_ws(
        &self,
        _context: &str,
        _ws_url: &str,
        _doc_url: Option<&str>,
    ) -> Option<String> {
        None
    }
    /// Insert cookies into one context's jar by explicit fields
    /// (M42). Default: no-op.
    fn set_cookies_for_context(&mut self, _context: &str, _cookies: Vec<CookieInput>) {}
    /// M233: `document.cookie` read for `url` in one
    /// context (non-HttpOnly only). Default: empty.
    fn document_cookie(&self, _context: &str, _url: &str) -> String {
        String::new()
    }
    /// M233: `document.cookie` write of one cookie-string
    /// for `url` in one context. Default: no-op.
    fn set_document_cookie(&self, _context: &str, _url: &str, _value: &str) {}
    /// Empty one context's cookie jar (M42). Default: no-op.
    fn clear_cookies_for_context(&mut self, _context: &str) {}
    /// Delete cookies of one context matching ALL given filters
    /// (M42; `None` = wildcard). Default: no-op.
    fn delete_cookies_for_context(
        &mut self,
        _context: &str,
        _name: Option<&str>,
        _domain: Option<&str>,
        _path: Option<&str>,
    ) {
    }
    /// Drop one context's jar AND cache entirely (M42): called
    /// when the browser context is disposed. Default: no-op.
    fn drop_context(&mut self, _context: &str) {}
}

/// No-network client (used when the `network` feature is off, and in
/// tests that must prove offline behaviour). Every fetch fails.
pub struct NullClient {
    config: NetConfig,
}

impl NullClient {
    pub fn new() -> Self {
        NullClient {
            config: NetConfig::default(),
        }
    }
}

impl Default for NullClient {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpClient for NullClient {
    fn fetch(&mut self, _context: &str, _url: &str) -> Result<HttpResponse, NetError> {
        Err(NetError::Io("networking disabled".to_string()))
    }

    fn fetch_no_cache(&mut self, _context: &str, _url: &str) -> Result<HttpResponse, NetError> {
        Err(NetError::Io("networking disabled".to_string()))
    }

    fn fetch_raw(&mut self, _context: &str, _url: &str) -> Result<HttpResponse, NetError> {
        Err(NetError::Io("networking disabled".to_string()))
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

// ---------------------------------------------------------------------
// Network-gated implementation (hyper + rustls).
// ---------------------------------------------------------------------

#[cfg(feature = "network")]
mod net {
    use super::*;
    use std::pin::Pin;
    use std::sync::Arc;
    use bytes::Bytes;
    use http::{Request, Response};
    use http_body_util::{BodyExt, Full, Limited};
    use hyper::body::Incoming;
    use hyper_rustls::HttpsConnectorBuilder;
    use hyper_util::client::legacy::connect::dns::Name;
    use hyper_util::client::legacy::connect::HttpConnector;
    use hyper_util::client::legacy::Client;
    use hyper_util::rt::{TokioExecutor, TokioTimer};

    use crate::cache::{build_cached, header as find_header, MemoryCache};
    use crate::cookies::CookieJar;
    use crate::redirect::{is_redirect, location_includes_credentials, parse_http_url, resolve_redirect};

    /// One HTTP request/response round trip. The test seam: a fake
    /// transport returns canned responses without a socket.
    /// M202: `policy` is the send's egress constraint (PNA
    /// address space + pinned DNS answers); fakes ignore it.
    pub trait Transport: Send + Sync {
        fn send(
            &self,
            req: Request<Full<Bytes>>,
            policy: &EgressPolicy,
        ) -> Pin<Box<dyn std::future::Future<Output = Result<Response<Incoming>, NetError>> + Send + '_>>;
    }

    tokio::task_local! {
        /// M202: validated DNS answers for the send currently
        /// running on this task, keyed by lowercase host. The
        /// connector's resolver returns these instead of
        /// re-resolving, so the IP that was PNA-validated is
        /// the IP that gets connected to (no TOCTOU window
        /// for a TTL-0 rebinding flip between check and
        /// connect). Set per send in `HyperTransport::send`;
        /// `fetch_many` tasks each carry their own.
        static PINNED_ADDRS: std::collections::HashMap<String, Vec<std::net::SocketAddr>>;
    }

    /// M202 H10: the connector's DNS resolver. Two duties:
    /// (1) return the task's pinned, already-validated
    /// answers when present; (2) otherwise resolve normally
    /// but DROP answers more private than this pool's
    /// `max_space` — the backstop for sends that were not
    /// pre-resolved (a hostname target of a loopback
    /// initiator needs no check; a public pool must still
    /// never dial a private answer if DNS flips under it).
    /// All answers dropped = a hard error naming PNA, never
    /// a silent fallback to the private address.
    #[derive(Clone)]
    struct FilteringResolver {
        max_space: AddressSpace,
    }

    impl tower_service::Service<Name> for FilteringResolver {
        type Response = std::vec::IntoIter<std::net::SocketAddr>;
        type Error = std::io::Error;
        type Future = Pin<
            Box<
                dyn std::future::Future<
                        Output = Result<Self::Response, Self::Error>,
                    > + Send,
            >,
        >;

        fn poll_ready(
            &mut self,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Result<(), Self::Error>> {
            std::task::Poll::Ready(Ok(()))
        }

        fn call(&mut self, name: Name) -> Self::Future {
            let max_space = self.max_space;
            let host = name.as_str().to_ascii_lowercase();
            // Pinned answers for exactly this host win. (A
            // redirect hop re-pins under its own host; the
            // map holds one entry per send.)
            let pinned = PINNED_ADDRS
                .try_with(|map| map.get(&host).cloned())
                .ok()
                .flatten();
            Box::pin(async move {
                if let Some(addrs) = pinned {
                    if !addrs.is_empty() {
                        return Ok(addrs.into_iter());
                    }
                }
                let lookup_host = host.clone();
                let resolved = tokio::task::spawn_blocking(move || {
                    use std::net::ToSocketAddrs;
                    (lookup_host.as_str(), 0)
                        .to_socket_addrs()
                        .map(|it| it.collect::<Vec<_>>())
                })
                .await
                .map_err(|e| {
                    std::io::Error::new(std::io::ErrorKind::Interrupted, e)
                })??;
                let kept: Vec<std::net::SocketAddr> = resolved
                    .into_iter()
                    .filter(|a| address_space_of_ip(a.ip()) <= max_space)
                    .collect();
                if kept.is_empty() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        format!(
                            "private network access blocked: {host} resolves \
                             outside the initiator address space"
                        ),
                    ));
                }
                Ok(kept.into_iter())
            })
        }
    }

    type PooledClient = Client<
        hyper_rustls::HttpsConnector<HttpConnector<FilteringResolver>>,
        Full<Bytes>,
    >;

    /// The real transport: hyper-util legacy clients over an
    /// `HttpsConnector` (rustls + webpki-roots, verification
    /// on). M202: THREE clients, one per PNA address space,
    /// each with its own connection pool + filtering
    /// resolver. Pool partitioning is load-bearing: a pooled
    /// connection to a rebinding hostname opened by a
    /// loopback/private context must never be reused by a
    /// public context (the resolver would not even run on
    /// reuse). A send picks the pool for its `max_space`.
    pub struct HyperTransport {
        public: PooledClient,
        private: PooledClient,
        loopback: PooledClient,
    }

    impl HyperTransport {
        pub fn new(connect_timeout: Duration) -> Self {
            fn build(
                connect_timeout: Duration,
                max_space: AddressSpace,
            ) -> PooledClient {
                let mut http =
                    HttpConnector::new_with_resolver(FilteringResolver {
                        max_space,
                    });
                http.set_connect_timeout(Some(connect_timeout));
                http.enforce_http(false);
                let connector = HttpsConnectorBuilder::new()
                    .with_webpki_roots()
                    .https_or_http()
                    .enable_http1()
                    .enable_http2()
                    .wrap_connector(http);
                // M123: pool hygiene — evict idle keep-alive
                // connections after 4 s. The shortest common
                // server-side keep-alive timeout is 5 s (Node
                // `http` and Apache defaults), so 4 s stays
                // under it with 1 s margin; nginx (75 s) and
                // longer timeouts are far above. Without a
                // pool timer the timeout never fires
                // (hyper-util: "A `Timer` is required for this
                // to take effect"), so the timer is mandatory,
                // not optional. Eviction costs one fresh
                // connection per revisit after >4 s idle —
                // cheap against a failed navigation. The
                // timeout alone cannot close the race (a
                // server may close a connection at any moment,
                // even inside the window) — the retry in
                // `fetch_async` is the correctness fix; this
                // keeps the retry rare.
                Client::builder(TokioExecutor::new())
                    .pool_idle_timeout(Duration::from_secs(4))
                    .pool_timer(TokioTimer::new())
                    .build(connector)
            }
            HyperTransport {
                public: build(connect_timeout, AddressSpace::Public),
                private: build(connect_timeout, AddressSpace::Private),
                loopback: build(connect_timeout, AddressSpace::Loopback),
            }
        }
    }

    impl Transport for HyperTransport {
        fn send(
            &self,
            req: Request<Full<Bytes>>,
            policy: &EgressPolicy,
        ) -> Pin<Box<dyn std::future::Future<Output = Result<Response<Incoming>, NetError>> + Send + '_>> {
            let client = match policy.max_space {
                AddressSpace::Public => self.public.clone(),
                AddressSpace::Private => self.private.clone(),
                AddressSpace::Loopback => self.loopback.clone(),
            };
            // Pin under the request's host so the resolver
            // can match it (and only it).
            let mut pinned = std::collections::HashMap::new();
            if !policy.pinned.is_empty() {
                if let Some(host) = req.uri().host() {
                    pinned.insert(
                        host.trim_matches(|c| c == '[' || c == ']')
                            .to_ascii_lowercase(),
                        policy.pinned.clone(),
                    );
                }
            }
            Box::pin(async move {
                PINNED_ADDRS
                    .scope(pinned, async move {
                        client.request(req).await.map_err(classify_client_error)
                    })
                    .await
            })
        }
    }

    /// Classify a hyper-util client error into a `NetError`. TLS
    /// failures (rustls in the error chain) are `Tls`; DNS failures
    /// are `Dns`; other connect-phase failures are `Connect`.
    /// (Timeouts are handled by the caller's `tokio::time::timeout`
    /// wrapper, not here: this error type has no timeout predicate.)
    ///
    /// The chain is walked through BOTH `Error::source()` and
    /// `io::Error::get_ref()`: rustls handshake failures arrive as
    /// `io::Error(InvalidData)` nested inside an `io::Error(Other)`,
    /// and `source()` returns `None` for those even though
    /// `get_ref()` still holds the inner error (verified against a
    /// local `openssl s_server` with a self-signed cert).
    pub fn classify_client_error(err: hyper_util::client::legacy::Error) -> NetError {
        // Collect every error in the chain (source + io payload).
        // Lifetimes are tied to the borrow of `err`.
        let mut chain: Vec<&dyn std::error::Error> = vec![&err];
        let mut i = 0;
        while i < chain.len() {
            let e = chain[i];
            i += 1;
            if let Some(source) = e.source() {
                chain.push(source);
            }
            if let Some(io) = e.downcast_ref::<std::io::Error>() {
                if let Some(inner) = io.get_ref() {
                    chain.push(inner);
                }
            }
        }
        // M202: the PNA filtering resolver's refusal is a
        // policy block, not a DNS/connect failure.
        for e in &chain {
            let msg = e.to_string();
            if msg.contains("private network access blocked") {
                return NetError::Blocked(msg);
            }
        }
        for e in &chain {
            if let Some(rustls_err) = e.downcast_ref::<rustls::Error>() {
                return NetError::Tls(rustls_err.to_string());
            }
            let msg = e.to_string().to_ascii_lowercase();
            if msg.contains("invalid peer certificate")
                || msg.contains("unknownissuer")
                || msg.contains("certificate")
                || msg.contains("tls")
            {
                return NetError::Tls(e.to_string());
            }
        }
        for e in &chain {
            if let Some(io) = e.downcast_ref::<std::io::Error>() {
                use std::io::ErrorKind;
                match io.kind() {
                    ErrorKind::ConnectionRefused
                    | ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::NotFound
                    | ErrorKind::AddrNotAvailable => {
                        return NetError::Connect(io.to_string());
                    }
                    _ => {
                        let msg = io.to_string().to_ascii_lowercase();
                        if msg.contains("failed to lookup")
                            || msg.contains("name or service not known")
                            || msg.contains("temporary failure in name resolution")
                            || msg.contains("dns")
                        {
                            return NetError::Dns(io.to_string());
                        }
                    }
                }
            }
            let msg = e.to_string().to_ascii_lowercase();
            if msg.contains("dns") || msg.contains("failed to lookup") {
                return NetError::Dns(e.to_string());
            }
        }
        if err.is_connect() {
            return NetError::Connect(err.to_string());
        }
        NetError::Io(err.to_string())
    }

    /// Mutable fetch state, kept separate from the runtime so
    /// `fetch_with_cache` can borrow the runtime and the state
    /// disjointly (`Runtime::block_on` + `fetch_async(&self)`).
    ///
    /// M42: the cookie jar and the HTTP cache are PER BROWSER
    /// CONTEXT (one jar + one cache per context id, created
    /// lazily on first use) — a cookie or a cached body from
    /// context A never reaches context B.
    ///
    /// M44: the jars and caches live behind `std::sync::Mutex`
    /// so concurrent `fetch_many` tasks can share `&ClientState`.
    /// Every lock is held ONLY for one short synchronous map
    /// operation — NEVER across an `.await`. On the
    /// current-thread runtime a `std::Mutex` held across an
    /// await would deadlock the whole runtime (the waiting task
    /// blocks the thread the holder needs); the `with_*`
    /// helpers below make that shape impossible to write.
    struct ClientState {
        config: NetConfig,
        cookies: std::sync::Mutex<HashMap<String, CookieJar>>,
        cache: std::sync::Mutex<HashMap<String, MemoryCache>>,
        /// M201 H3: HSTS hosts -> (expiry, includeSubDomains).
        hsts: std::sync::Mutex<HashMap<String, (std::time::SystemTime, bool)>>,
        /// M202 H10: successful PNA preflights, keyed by
        /// (initiator origin, target origin, method) ->
        /// expiry. Shared across forks like the jars: an
        /// opt-in the server granted one origin is not
        /// re-asked per tab, and never transfers to another
        /// initiator origin (it is in the key).
        pna_preflights:
            std::sync::Mutex<HashMap<(String, String, String), std::time::SystemTime>>,
    }

    /// M123: is a failed `send` worth exactly one retry? Only the
    /// dead-pooled-connection signature — `Connect`/`Io` from
    /// `classify_client_error`. NEVER retry `Tls`, `Dns`,
    /// `Timeout`, `Aborted`, or any other error: those are real
    /// failures, not a stale connection, and retrying them would
    /// mask the real cause.
    fn is_retryable_send_error(e: &NetError) -> bool {
        matches!(e, NetError::Connect(_) | NetError::Io(_))
    }

    /// M123: is the method safe to retry? A retried POST could
    /// double-submit (M65 POST bodies), so only the safe methods
    /// retry. Case-insensitive; the method string is already
    /// validated above the send.
    fn is_safe_method(method: &str) -> bool {
        method.eq_ignore_ascii_case("get")
            || method.eq_ignore_ascii_case("head")
            || method.eq_ignore_ascii_case("options")
            || method.eq_ignore_ascii_case("trace")
    }

    impl ClientState {
        /// Lock a state map, recovering from poisoning: a task
        /// that panicked while holding the lock must not wedge
        /// every later fetch.
        fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
            m.lock().unwrap_or_else(|e| e.into_inner())
        }

        /// Run `f` on the context's cache (created with the
        /// configured caps on first use — NOT
        /// `MemoryCache::default()`, that one has zero caps and
        /// would evict everything it stores) under the cache
        /// lock. The lock is released when this returns; `f` is
        /// synchronous, so it can never be held across an await.
        fn with_cache<R>(&self, context: &str, f: impl FnOnce(&mut MemoryCache) -> R) -> R {
            let mut cache = Self::lock(&self.cache);
            let (max_entries, max_bytes) =
                (self.config.cache_max_entries, self.config.cache_max_bytes);
            let entry = cache
                .entry(context.to_string())
                .or_insert_with(|| MemoryCache::new(max_entries, max_bytes));
            f(entry)
        }

        /// Same shape for the context's cookie jar (created empty
        /// on first use).
        fn with_cookies<R>(&self, context: &str, f: impl FnOnce(&mut CookieJar) -> R) -> R {
            let mut jars = Self::lock(&self.cookies);
            let jar = jars.entry(context.to_string()).or_default();
            f(jar)
        }
    }

    /// Max concurrent fetches in one `fetch_many` batch (M44):
    /// 6 — Chrome's per-host connection limit. One global cap
    /// (not per host): the common case is a single host, and a
    /// global cap also bounds transient memory (each in-flight
    /// fetch buffers up to `max_body_bytes` before the loader's
    /// per-resource cap rejects it). Rationale recorded in
    /// `docs/LOAD_LATENCY_EVALUATION.md` §9.
    const MAX_CONCURRENT_FETCHES: usize = 6;

    /// The real client: hyper + rustls. Owns one tokio current-thread
    /// runtime (built once — a fresh runtime per fetch costs ~68 µs,
    /// measured in the M6 spike, but owning one is still cheaper and
    /// keeps connection reuse possible).
    pub struct HyperClient {
        runtime: tokio::runtime::Runtime,
        // M46: shared with forks (`Arc`) so a preload thread's
        // client reads/writes the SAME jars + caches. The
        // `Mutex`es inside are never held across an `.await`
        // (M44) — safe to share across threads.
        state: Arc<ClientState>,
        // NOT shared: the transport (hyper-util legacy client +
        // connection pool) is RUNTIME-BOUND — a pooled
        // connection is registered with the runtime that created
        // it, and reusing it from another runtime's `block_on`
        // hangs until the total timeout (proven by the M46 fork
        // test: the third fork's request never reached the
        // server). Every fork builds its own transport; only the
        // jars + caches are shared.
        transport: Arc<dyn Transport>,
    }

    impl HyperClient {
        pub fn new(config: NetConfig) -> Result<Self, NetError> {
            let transport = Arc::new(HyperTransport::new(config.connect_timeout));
            Self::with_transport(config, transport)
        }

        /// Test seam: build a client over an injected transport.
        pub fn with_transport(
            config: NetConfig,
            transport: Arc<dyn Transport>,
        ) -> Result<Self, NetError> {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| NetError::Io(format!("cannot start runtime: {e}")))?;
            Ok(HyperClient {
                runtime,
                state: Arc::new(ClientState {
                    cache: std::sync::Mutex::new(HashMap::new()),
                    cookies: std::sync::Mutex::new(HashMap::new()),
                    hsts: std::sync::Mutex::new(HashMap::new()),
                    pna_preflights: std::sync::Mutex::new(HashMap::new()),
                    config,
                }),
                transport,
            })
        }

        fn fetch_with_cache(
            &mut self,
            context: &str,
            url: &str,
            use_cache: bool,
            raw: bool,
            headers: &[(String, String)],
            method: &str,
            body: Option<&[u8]>,
            credentials: Option<FetchCredentials>,
            req_ctx: RequestContext,
        ) -> Result<HttpResponse, NetError> {
            let total = self.state.config.total_timeout;
            let HyperClient { runtime, state, transport } = self;
            let headers = headers.to_vec();
            let context = context.to_string();
            let method = method.to_string();
            let body = body.map(|b| b.to_vec());
            runtime.block_on(async {
                match tokio::time::timeout(
                    total,
                    state.fetch_async(transport, &context, url, use_cache, raw, &headers, &method, body.as_deref(), credentials, &req_ctx),
                )
                .await
                {
                    Ok(result) => result,
                    Err(_) => Err(NetError::Timeout),
                }
            })
        }
    }

    impl ClientState {
        fn hsts_applies(&self, host: &str) -> bool {
            let host = host.to_ascii_lowercase();
            let now = std::time::SystemTime::now();
            let map = ClientState::lock(&self.hsts);
            map.iter().any(|(h, (exp, sub))| {
                *exp > now && (host == *h || (*sub && host.ends_with(&format!(".{h}"))))
            })
        }

        fn hsts_upgrade(&self, url: VeyraUrl) -> VeyraUrl {
            if !url.scheme.eq_ignore_ascii_case("http") { return url; }
            if !self.hsts_applies(&url.host) { return url; }
            let mut upgraded = url.clone();
            upgraded.scheme = "https".to_string();
            if upgraded.port == Some(80) { upgraded.port = None; }
            upgraded
        }

        fn hsts_store(&self, host: &str, value: &str) {
            // Chrome ignores STS for IP literals / localhost.
            if host.eq_ignore_ascii_case("localhost")
                || host.parse::<std::net::IpAddr>().is_ok()
            {
                return;
            }
            let mut max_age: Option<u64> = None;
            let mut sub = false;
            for part in value.split(';') {
                let part = part.trim();
                if let Some(v) = part.to_ascii_lowercase().strip_prefix("max-age=") {
                    max_age = v.trim().trim_matches('"').parse().ok();
                } else if part.eq_ignore_ascii_case("includeSubDomains") {
                    sub = true;
                }
            }
            let Some(age) = max_age else { return };
            let host = host.to_ascii_lowercase();
            let mut map = ClientState::lock(&self.hsts);
            if age == 0 {
                map.remove(&host);
            } else if let Some(exp) = std::time::SystemTime::now()
                .checked_add(Duration::from_secs(age))
            {
                map.insert(host, (exp, sub));
            }
        }

        /// M202 H10: PNA enforcement for ONE hop — resolve
        /// the target (when its space is not literal-known),
        /// decide whether a preflight opt-in is required,
        /// run it when it is, and return the egress policy
        /// (pool class + pinned answers) the send must use.
        ///
        /// No initiator / exempt kind / loopback initiator /
        /// same-host: unrestricted-or-initiator-class policy,
        /// no resolution (local dev and automation keep
        /// working exactly as before). Otherwise the target
        /// hostname is resolved HERE and the answers are
        /// pinned into the policy, so the connector dials a
        /// validated IP — a DNS-rebinding hostname that
        /// answers private/loopback to a public page is
        /// caught before any socket to it opens (the
        /// preflight itself is the only contact, and only
        /// when the request would need opt-in anyway).
        ///
        /// Residual, honest: an initiator HOSTNAME is
        /// assumed public (its resolved space is not stored
        /// on the document); a private-hostname page asking
        /// a private target may be asked for a preflight it
        /// does not strictly need. Fail-closed direction.
        async fn enforce_pna(
            &self,
            transport: &Arc<dyn Transport>,
            initiator: Option<&VeyraUrl>,
            target: &VeyraUrl,
            kind: RequestKind,
            method: &str,
            extra_headers: &[(String, String)],
            credentials_include: bool,
        ) -> Result<EgressPolicy, NetError> {
            let Some(init) = initiator else {
                return Ok(EgressPolicy::default());
            };
            if !pna_applies(kind, method) {
                return Ok(EgressPolicy::default());
            }
            let initiator_space = address_space_of_host(&init.host)
                .unwrap_or(AddressSpace::Public);
            if initiator_space == AddressSpace::Loopback {
                return Ok(EgressPolicy::default());
            }
            // Same host: initiator and target share a space
            // by definition, whatever DNS says.
            if init.host.eq_ignore_ascii_case(&target.host) {
                return Ok(EgressPolicy {
                    max_space: AddressSpace::Loopback,
                    pinned: Vec::new(),
                });
            }
            let port = target.effective_port().unwrap_or(80);
            // Target answers: literal / localhost / .local
            // are known without DNS; a hostname is resolved
            // now and pinned.
            let (addrs, target_space) =
                match address_space_of_host(&target.host) {
                    Some(space) => {
                        let pinned = target
                            .host
                            .trim_matches(|c| c == '[' || c == ']')
                            .parse::<std::net::IpAddr>()
                            .map(|ip| vec![std::net::SocketAddr::new(ip, port)])
                            .unwrap_or_default();
                        (pinned, space)
                    }
                    None => {
                        let resolved: Vec<std::net::SocketAddr> =
                            tokio::net::lookup_host((target.host.as_str(), port))
                                .await
                                .map_err(|e| NetError::Dns(e.to_string()))?
                                .collect();
                        if resolved.is_empty() {
                            return Err(NetError::Dns(format!(
                                "no addresses for {}",
                                target.host
                            )));
                        }
                        let space = resolved
                            .iter()
                            .map(|a| address_space_of_ip(a.ip()))
                            .max()
                            .unwrap_or(AddressSpace::Public);
                        (resolved, space)
                    }
                };
            if target_space <= initiator_space {
                // No opt-in needed. Pin the answers (filtered
                // to the initiator class as belt-and-braces)
                // and send from the initiator-class pool.
                let pinned: Vec<std::net::SocketAddr> = addrs
                    .into_iter()
                    .filter(|a| address_space_of_ip(a.ip()) <= initiator_space)
                    .collect();
                return Ok(EgressPolicy {
                    max_space: initiator_space,
                    pinned,
                });
            }
            // Private-network request: needs the server's
            // opt-in via PNA preflight, or it blocks. A
            // request that IS a CORS preflight (OPTIONS +
            // Access-Control-Request-Method) preflights for
            // the ACTUAL method, so the main request then
            // hits the preflight cache instead of asking a
            // third time. (Spec folds PNA into the CORS
            // preflight itself; Veyra's CORS layer cannot
            // know a hostname's resolved space, so the net
            // layer owns PNA and the two preflights stay
            // separate — one extra OPTIONS, documented.)
            let actual_method = if method.eq_ignore_ascii_case("options") {
                extra_headers
                    .iter()
                    .find(|(k, _)| {
                        k.eq_ignore_ascii_case("access-control-request-method")
                    })
                    .map(|(_, v)| v.trim().to_ascii_uppercase())
                    .unwrap_or_else(|| method.to_ascii_uppercase())
            } else {
                method.to_ascii_uppercase()
            };
            let initiator_origin = init.serialize_origin();
            let target_origin = target.serialize_origin();
            let cache_key = (
                initiator_origin.clone(),
                target_origin,
                actual_method.clone(),
            );
            let cached = {
                let map = ClientState::lock(&self.pna_preflights);
                map.get(&cache_key)
                    .is_some_and(|exp| *exp > std::time::SystemTime::now())
            };
            if !cached {
                let max_age = self
                    .pna_preflight(
                        transport,
                        target,
                        &initiator_origin,
                        &actual_method,
                        extra_headers,
                        credentials_include,
                        &addrs,
                        target_space,
                    )
                    .await?;
                if let Some(expiry) = std::time::SystemTime::now()
                    .checked_add(Duration::from_secs(max_age))
                {
                    ClientState::lock(&self.pna_preflights)
                        .insert(cache_key, expiry);
                }
            }
            // Opted in: send from the TARGET-class pool with
            // the validated answers pinned. A later request
            // from another public origin still needs its own
            // preflight (initiator origin is in the cache
            // key) before it may use this pool.
            Ok(EgressPolicy { max_space: target_space, pinned: addrs })
        }

        /// M202 H10: one PNA preflight — `OPTIONS` to the
        /// target URL with `Origin`,
        /// `Access-Control-Request-Method` and
        /// `Access-Control-Request-Private-Network: true`,
        /// no cookies, no credentials, redirects NOT
        /// followed. Opt-in is `Access-Control-Allow-
        /// Private-Network: true` plus a CORS-passing
        /// `Access-Control-Allow-Origin` (exact origin, or
        /// `*` only when the main request is not
        /// credentialed) on a 2xx. Returns the cacheable
        /// max-age (default 5 s, capped at 2 h like Chrome).
        /// Anything else is a hard `Blocked` — the main
        /// request is never sent.
        #[allow(clippy::too_many_arguments)]
        async fn pna_preflight(
            &self,
            transport: &Arc<dyn Transport>,
            target: &VeyraUrl,
            initiator_origin: &str,
            actual_method: &str,
            extra_headers: &[(String, String)],
            credentials_include: bool,
            addrs: &[std::net::SocketAddr],
            target_space: AddressSpace,
        ) -> Result<u64, NetError> {
            let blocked = |why: &str| {
                NetError::Blocked(format!(
                    "private network access: {} ({why})",
                    target.to_display()
                ))
            };
            let mut req = Request::builder()
                .method("OPTIONS")
                .uri(target.to_display())
                .header("user-agent", self.config.user_agent.clone())
                .header("accept", "*/*")
                .header("origin", initiator_origin)
                .header("access-control-request-method", actual_method)
                .header("access-control-request-private-network", "true")
                .body(Full::new(Bytes::new()))
                .map_err(|e| NetError::InvalidUrl(e.to_string()))?;
            // Name the main request's non-safelisted headers
            // so one opt-in can cover them (the CORS
            // preflight asks separately; repeating the names
            // here is spec-shaped and harmless).
            let mut names: Vec<String> = Vec::new();
            for (k, _) in extra_headers {
                let lower = k.to_ascii_lowercase();
                if matches!(
                    lower.as_str(),
                    "accept"
                        | "accept-language"
                        | "content-language"
                        | "content-type"
                        | "origin"
                        | "referer"
                        | "cookie"
                        | "access-control-request-method"
                        | "access-control-request-headers"
                        | "access-control-request-private-network"
                ) || names.contains(&lower)
                {
                    continue;
                }
                names.push(lower);
            }
            if !names.is_empty() {
                if let Ok(value) = names.join(",").parse::<http::header::HeaderValue>()
                {
                    req.headers_mut()
                        .insert("access-control-request-headers", value);
                }
            }
            let policy = EgressPolicy {
                max_space: target_space,
                pinned: addrs.to_vec(),
            };
            let resp = transport
                .send(req, &policy)
                .await
                .map_err(|_| blocked("preflight request failed"))?;
            let status = resp.status().as_u16();
            let headers: Vec<(String, String)> = resp
                .headers()
                .iter()
                .map(|(k, v)| {
                    (
                        k.as_str().to_string(),
                        String::from_utf8_lossy(v.as_bytes()).into_owned(),
                    )
                })
                .collect();
            // Drain (bounded) so the connection can pool.
            let _ = Limited::new(resp.into_body(), 64 * 1024).collect().await;
            if !(200..300).contains(&status) {
                return Err(blocked("preflight not ok"));
            }
            match find_header(&headers, "access-control-allow-private-network") {
                Some(v) if v.trim().eq_ignore_ascii_case("true") => {}
                _ => return Err(blocked("no Access-Control-Allow-Private-Network: true")),
            }
            match find_header(&headers, "access-control-allow-origin") {
                Some(v) if v.trim() == initiator_origin => {}
                Some(v) if v.trim() == "*" && !credentials_include => {}
                _ => return Err(blocked("preflight Access-Control-Allow-Origin mismatch")),
            }
            let max_age = find_header(&headers, "access-control-max-age")
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(5)
                .min(7200);
            Ok(max_age)
        }

        /// Async fetch body: cache lookup, redirect loop, cookie and
        /// cache updates. The sync `fetch` wraps this in the total
        /// timeout and `block_on`. When `raw` is true, HTTP error
        /// statuses (4xx/5xx) are returned as responses instead of
        /// `NetError::HttpStatus` (the `fetch()` Web API needs the
        /// status and body of a 404); redirects are still followed
        /// and the cache still applies.
        ///
        /// M44: takes `&self` — concurrent `fetch_many` tasks
        /// share the state. Cookies/cache go through the
        /// `with_*` helpers (short lock, never across `.await`).
        /// M46: the transport is a PARAMETER, not part of the
        /// shared state — it is runtime-bound (see `HyperClient`),
        /// so each client (and each fork) passes its own.
        async fn fetch_async(
            &self,
            transport: &Arc<dyn Transport>,
            context: &str,
            url: &str,
            use_cache: bool,
            raw: bool,
            extra_headers: &[(String, String)],
            method: &str,
            body: Option<&[u8]>,
            credentials: Option<FetchCredentials>,
            req_ctx: &RequestContext,
        ) -> Result<HttpResponse, NetError> {
            let mut current = parse_http_url(url)?;
            // M201 H3: HSTS upgrade before cache/policy.
            current = self.hsts_upgrade(current);
            // M201 H4 / M202 H10: policy on the initial URL,
            // before the cache can serve a body fetched
            // earlier — mixed content (pure) plus PNA
            // enforcement (resolve + pin + preflight opt-in).
            // `egress` is re-derived per redirect hop below.
            let initiator_url = req_ctx.initiator.as_deref()
                .and_then(|u| parse_http_url(u).ok());
            check_request_policy(initiator_url.as_ref(), &current, req_ctx.kind, method)?;
            let credentials_include = match &credentials {
                None => true,
                Some(c) => c.mode == CredentialsMode::Include,
            };
            let mut egress = self
                .enforce_pna(
                    transport,
                    initiator_url.as_ref(),
                    &current,
                    req_ctx.kind,
                    method,
                    extra_headers,
                    credentials_include,
                )
                .await?;
            // M140: parse the request origin once (the document
            // URL); the per-hop cookie decision is evaluated
            // against it. An unparseable origin yields `None` —
            // `cookies_allowed` then never attaches under
            // `SameOrigin` (a file:// document's same-origin
            // fetches never reach this HTTP client anyway) while
            // `Omit`/`Include` still decide without it.
            let request_origin = credentials
                .as_ref()
                .and_then(|c| parse_http_url(&c.origin).ok());
            // M140: the redirect taint — set once ANY earlier hop
            // was cross-origin with the request origin; sticky
            // for the rest of the chain (Fetch §4.1 step 12 +
            // §4.6 step 3; live spec §2.4 flip).
            let mut tainted = false;
            // M65: a non-GET request never touches the cache (no
            // read, no write, no revalidation). The local override
            // covers the lookup, the revalidation headers and the
            // 2xx write below in one place; GET behaviour is
            // unchanged.
            let is_get = method.eq_ignore_ascii_case("get");
            let use_cache = use_cache && is_get;
            // M65: the request-body cap is the response-body cap
            // (10 MB, `max_body_bytes`) — a body over it is an
            // honest `BodyTooLarge`, enforced where the body
            // enters the client so every entry point shares it.
            let body_len = body.map_or(0, |b| b.len());
            if body_len > self.config.max_body_bytes {
                return Err(NetError::BodyTooLarge {
                    limit: self.config.max_body_bytes,
                });
            }
            // Redirect hops followed so far (M39): recorded for
            // the engine's `redirectResponse` chain.
            let mut hops: Vec<RedirectHop> = Vec::new();
            // M220 A200-M1/M11: the request headers the cache
            // keys on (`Vary` selecting fields + Authorization)
            // — caller headers plus the ones this client always
            // sends itself.
            let selecting_headers: Vec<(String, String)> = {
                let mut v = extra_headers.to_vec();
                if !v.iter().any(|(k, _)| k.eq_ignore_ascii_case("accept-encoding")) {
                    v.push(("accept-encoding".to_string(), ACCEPT_ENCODING.to_string()));
                }
                if !v.iter().any(|(k, _)| k.eq_ignore_ascii_case("accept")) {
                    v.push(("accept".to_string(), "*/*".to_string()));
                }
                v
            };
            // M270 freshness: a request `Cache-Control:
            // no-cache` always revalidates (never a fresh
            // hit), but the stored entry still answers 304s.
            let request_no_cache = extra_headers.iter().any(|(k, v)| {
                k.eq_ignore_ascii_case("cache-control")
                    && v.to_ascii_lowercase().contains("no-cache")
            });
            // Fresh cache hit: no network at all. The cache is
            // the CONTEXT's cache (M42) — a body cached under
            // another context is never served here.
            if use_cache && !request_no_cache {
                if let Some(cached) = self.with_cache(context, |c| c.get(&current.to_display(), &selecting_headers))
                {
                    return Ok(HttpResponse {
                        status: cached.status,
                        headers: cached.headers,
                        body: cached.body,
                        final_url: current.to_display(),
                        from_cache: true,
                        version: cached.version.clone(),
                        redirects: hops,
                    });
                }
            }
            let mut revalidate: Vec<(String, String)> = if use_cache {
                self.with_cache(context, |c| {
                    c.revalidate_headers(&current.to_display(), &selecting_headers)
                })
            } else {
                Vec::new()
            };
            // M123: whether the current redirect hop already used
            // its one retry (reset after every successful send, so
            // each hop gets its own).
            let mut retried_this_hop = false;
            // M145: loop-owned request state (Fetch §4.5 steps
            // 12+13 mutate the request across redirect hops, so
            // the method/body/headers must be owned by the loop,
            // not re-read from the parameters each hop):
            // `cur_method`/`cur_body` — step 12 converts POST to
            // GET + null body; once converted they stay converted
            // (a later 307 does NOT restore POST). `cur_headers`
            // — step 13 filters it. `stripped` — the step-13
            // latch: set the first time a hop changes origin,
            // permanent for the rest of the chain.
            let mut cur_method = method.to_string();
            let mut cur_body: Option<Vec<u8>> = body.map(|b| b.to_vec());
            let mut cur_headers: Vec<(String, String)> = extra_headers.to_vec();
            let mut stripped = false;
            let mut redirects = 0usize;
            loop {
                // M145: the request is built from the loop-owned
                // state. Before M145 a redirect hop resent the
                // SAME method + body — no 303→GET conversion
                // (the old M65 comment); the record's method
                // stays truthful on every hop.
                let http_method = http::Method::from_bytes(cur_method.as_bytes())
                    .map_err(|_| NetError::InvalidUrl(format!("invalid method {cur_method:?}")))?;
                let mut req = Request::builder()
                    .method(http_method)
                    .uri(current.to_display())
                    .header("user-agent", self.config.user_agent.clone())
                    .header("accept", "*/*")
                    .body(Full::new(Bytes::copy_from_slice(
                        cur_body.as_deref().unwrap_or(&[]),
                    )))
                    .map_err(|e| NetError::InvalidUrl(e.to_string()))?;
                for (k, v) in &cur_headers {
                    // M209 A200-M10: an invalid header is an
                    // error, not a silent drop — the caller
                    // asked for it to be sent.
                    let name = http::header::HeaderName::from_bytes(k.as_bytes())
                        .map_err(|_| NetError::Io(format!("invalid header name {k:?}")))?;
                    let value = v
                        .parse::<http::header::HeaderValue>()
                        .map_err(|_| NetError::Io(format!("invalid header value for {k:?}")))?;
                    req.headers_mut().insert(name, value);
                }
                // M201 H3: Referer per initiator policy (default
                // strict-origin-when-cross-origin), unless the
                // caller set one explicitly.
                if !cur_headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("referer")) {
                    if let Some(initiator) = &req_ctx.initiator {
                        if let Some(referer) = veyra_core::referer_for(
                            req_ctx.referrer_policy.as_deref(),
                            initiator,
                            &current.to_display(),
                        ) {
                            if let Ok(value) = referer.parse::<http::header::HeaderValue>() {
                                req.headers_mut().insert("referer", value);
                            }
                        }
                    }
                }
                // M220 A200-M11: advertise the content codings
                // we can decode (unless the caller set its own).
                if !req.headers().contains_key("accept-encoding") {
                    req.headers_mut().insert(
                        "accept-encoding",
                        ACCEPT_ENCODING.parse().expect("static header value"),
                    );
                }
                // M140: the taint is evaluated for THIS hop
                // BEFORE the credentials decision (Fetch §4.1
                // step 12 runs before the §4.6 step 3 decision):
                // once ANY hop — including this one — is
                // cross-origin with the request origin, the
                // fetch stays tainted for the rest of the chain,
                // so a redirect BACK to the request origin never
                // re-attaches (live spec §2.4 flip).
                if let Some(origin) = &request_origin {
                    if !same_origin_url(&current, origin) {
                        tainted = true;
                    }
                }
                // M140: the credentials channel — `None` = today's
                // unconditional attach (navigation / subresources);
                // `Some` enforces the per-hop rule (Omit never,
                // Include always, SameOrigin only while untainted
                // and same-origin with the request origin).
                let attach_cookies = match &credentials {
                    None => true,
                    Some(c) => cookies_allowed(
                        &c.mode,
                        &current,
                        request_origin.as_ref(),
                        tainted,
                    ),
                };
                if attach_cookies {
                    // M201 H5: SameSite context. Site-for-cookies
                    // = top-level host when known, else the
                    // initiator host; none = user navigation.
                    let site_host: Option<String> = req_ctx.top_level.as_deref()
                        .and_then(|u| parse_http_url(u).ok())
                        .map(|u| u.host)
                        .or_else(|| initiator_url.as_ref().map(|u| u.host.clone()));
                    let top_nav = req_ctx.kind == RequestKind::TopNavigation;
                    if let Some(cookie) = self.with_cookies(context, |j| {
                        j.header_for_ctx(&current, site_host.as_deref(), top_nav, &cur_method)
                    }) {
                        req.headers_mut().insert(
                            "cookie",
                            cookie
                                .parse()
                                .map_err(|e: http::header::InvalidHeaderValue| {
                                    NetError::Io(e.to_string())
                                })?,
                        );
                    }
                }
                // M142: `Origin` on cross-origin hops (Fetch §4.6
                // step 12 — a `cors`-mode request carries `Origin`).
                // The value is the serialized request origin (the
                // credentials channel's origin = the document URL).
                // M144 item 2 CORRECTS the M142 rule from the live
                // Fetch Standard (§3.2 step 3 + §4.1 step 12): there
                // is NO post-cross-origin-hop `Origin: null` rule —
                // the request's origin, serialized, is appended on
                // EVERY hop once the fetch is tainted `cors`,
                // including a redirect BACK to the request origin
                // (the plan's `null` premise was wrong — the `null`
                // values in §3.2 live only in step 4, the non-`cors`
                // non-GET/HEAD branch). The condition is therefore
                // the sticky `tainted` flag (already evaluated for
                // THIS hop above), not the current hop being
                // cross-origin. Same-origin-only chains stay
                // `Origin`-less (spec-correct for GET/HEAD; the
                // untainted non-GET/HEAD case is the M138 §5.3
                // follow-up, still open). An `Origin` already in
                // the extra headers — the `fetch()` binding's own
                // (same value), a preflight's, or an interception
                // override — is left alone, so the override wins
                // and there is never a double-send. Redirect hops
                // re-send the same document origin.
                // M220 A200-M12: Fetch §3.2 step 4 — a non-GET/HEAD
                // request carries `Origin` even same-origin (form
                // POSTs included; request_origin falls back to the
                // initiator for navigations).
                let origin_source = request_origin.as_ref().or(initiator_url.as_ref());
                if let Some(origin) = origin_source {
                    let method_needs_origin = !matches!(
                        cur_method.to_ascii_uppercase().as_str(),
                        "GET" | "HEAD"
                    );
                    if (tainted || method_needs_origin)
                        && !req.headers().contains_key("origin")
                    {
                        req.headers_mut().insert(
                            "origin",
                            origin
                                .serialize_origin()
                                .parse()
                                .map_err(|e: http::header::InvalidHeaderValue| {
                                    NetError::Io(e.to_string())
                                })?,
                        );
                    }
                }
                // M123: borrowed, not drained — a retried send
                // rebuilds this request and must carry the same
                // revalidation headers; they are cleared after a
                // successful send below.
                for (k, v) in revalidate.iter() {
                    let name = http::header::HeaderName::from_bytes(k.as_bytes())
                        .map_err(|_| NetError::Io(format!("invalid header name {k:?}")))?;
                    let value = v
                        .parse::<http::header::HeaderValue>()
                        .map_err(|_| NetError::Io(format!("invalid header value for {k:?}")))?;
                    req.headers_mut().insert(name, value);
                }
                // M123: retry-once for a stale pooled keep-alive
                // connection. The FIRST send after an idle gap can
                // fail with `Connect`/`Io` because the server
                // closed the idle connection and the pool handed
                // out the dead socket (the pool timeout shrinks
                // the window but cannot close it — a server may
                // close at any moment). Exactly one extra attempt,
                // safe methods only, `Connect`/`Io` only; the
                // second failure returns the original error
                // unchanged. The request is rebuilt fresh for the
                // same hop (the loop body re-runs: method, body,
                // headers, cookies, revalidation headers — a
                // failed send writes nothing, so the rebuild is
                // side-effect-free). Each redirect hop gets its
                // own single retry.
                let resp = match transport.send(req, &egress).await {
                    Ok(resp) => resp,
                    Err(e)
                        if !retried_this_hop
                            && is_retryable_send_error(&e)
                            && is_safe_method(&cur_method) =>
                    {
                        retried_this_hop = true;
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                // The send succeeded: the revalidation headers are
                // consumed by this hop (they only ever apply to
                // the original URL) and the next hop gets a fresh
                // retry. On the `continue` above `revalidate` is
                // still intact (borrowed, not drained), so the
                // retry request carries the same headers.
                retried_this_hop = false;
                revalidate.clear();
                let status = resp.status().as_u16();
                // M59: the negotiated version, read off the wire
                // response before the body is consumed.
                let version = version_string(resp.version());
                let mut headers: Vec<(String, String)> = resp
                    .headers()
                    .iter()
                    .map(|(k, v)| {
                        (
                            k.as_str().to_string(),
                            String::from_utf8_lossy(v.as_bytes()).into_owned(),
                        )
                    })
                    .collect();
                // M201 H3: record HSTS from https responses.
                if current.scheme.eq_ignore_ascii_case("https") {
                    if let Some(v) = find_header(&headers, "strict-transport-security") {
                        self.hsts_store(&current.host, &v);
                    }
                }
                // Store cookies from every response, including redirects.
                // They land in the CONTEXT's jar (M42).
                for (_, v) in headers
                    .iter()
                    .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
                {
                    self.with_cookies(context, |j| j.store(v, &current));
                }
                let location = find_header(&headers, "location");
                if is_redirect(status, location.as_deref()) {
                    // M144 item 3: Fetch §4.5 steps 9–10 — read
                    // the RAW `Location` string BEFORE resolving
                    // it (`VeyraUrl` strips userinfo on resolve,
                    // so a resolved target can never show the
                    // credentials). The block applies when the
                    // request is a `cors`-mode one — the channel
                    // being `Some` is the proxy for that (a
                    // `fetch()`/XHR/module request; navigation and
                    // subresources pass `None` and are never
                    // blocked, `tainted` being always false there)
                    // — AND the raw `Location` includes
                    // credentials AND (the fetch is already
                    // tainted `cors` — step 10, which also
                    // catches a cross-origin resource redirecting
                    // to a SAME-origin URL — OR the resolved
                    // target is not same-origin with the request
                    // origin — step 9). A same-origin target on
                    // an untainted fetch follows (spec-correct).
                    // Known limitation (recorded in the eval):
                    // the `credentials.is_some()` proxy also
                    // blocks a `fetch()` with `init.mode:
                    // "no-cors"` — the spec allows a credentialed
                    // redirect there; the gates use default cors
                    // mode. The §4.5 step 13 Authorization strip
                    // is built by M145, directly below.
                    let location_includes_creds = location
                        .as_deref()
                        .map_or(false, location_includes_credentials);
                    let target = resolve_redirect(
                        &current,
                        location.as_deref().unwrap_or(""),
                        redirects,
                        self.config.max_redirects,
                    )?;
                    if credentials.is_some()
                        && location_includes_creds
                        && (tainted
                            || request_origin.as_ref().map_or(false, |o| {
                                !same_origin_url(&target, o)
                            }))
                    {
                        return Err(NetError::CredentialedRedirect {
                            location: location.unwrap_or_default(),
                        });
                    }
                    // M145: Fetch §4.5 steps 12+13, in spec order,
                    // applied to the loop-owned request state
                    // (the M144 item-3 block above already ran).
                    // Step 12 — 301/302 + POST, or 303 + not
                    // GET/HEAD: method becomes GET, body becomes
                    // null, and the four request-body-header names
                    // are deleted. Runs on same-origin redirects
                    // too — it is NOT a cross-origin rule. Once
                    // converted, `cur_method`/`cur_body` stay
                    // converted for the rest of the chain.
                    let converts_to_get = (status == 301 || status == 302)
                        && cur_method.eq_ignore_ascii_case("post")
                        || status == 303
                            && !cur_method.eq_ignore_ascii_case("get")
                            && !cur_method.eq_ignore_ascii_case("head");
                    if converts_to_get {
                        cur_method = "GET".to_string();
                        cur_body = None;
                        cur_headers.retain(|(k, _)| !is_request_body_header_name(k));
                    }
                    // Step 13 — the moment one redirect hop
                    // changes origin, every header whose name is
                    // NOT one of the four CORS-safelisted names is
                    // deleted from the header list (above all
                    // `Authorization`). The trigger is the
                    // per-hop origin PAIR — `current` (the URL
                    // that answered) vs `target` (the
                    // locationURL) — NOT the M140 `tainted` flag:
                    // a fetch that STARTS cross-origin does not
                    // strip on a hop whose two ends share an
                    // origin (the A->B->B' trap), and the latch
                    // makes the strip permanent — stripped headers
                    // never come back on a later hop, even one
                    // that returns to an earlier origin. Engine
                    // headers (Origin, Cookie, User-Agent,
                    // `Accept: */*`) are added per hop AFTER the
                    // `cur_headers` insertion, so step 13 never
                    // touches them — matching the spec, where
                    // those are attached by the per-network-fetch
                    // steps (§4.6), not carried in the request
                    // header list across redirects.
                    if !same_origin_url(&current, &target) {
                        stripped = true;
                    }
                    if stripped {
                        cur_headers
                            .retain(|(k, _)| is_cors_safelisted_header_name(k));
                    }
                    // Record the hop (M39) before following it:
                    // the URL that answered, its status, the raw
                    // Location, and the hop's headers.
                    hops.push(RedirectHop {
                        url: current.to_display(),
                        status,
                        location,
                        headers: headers.clone(),
                        version: version.clone(),
                    });
                    redirects += 1;
                    current = self.hsts_upgrade(target);
                    // M202: every hop re-checks mixed content
                    // AND re-runs PNA enforcement — a public
                    // URL redirecting to a private/rebinding
                    // target is the same attack as linking it
                    // directly. Method here is the ORIGINAL
                    // method (a 303-converted GET keeps the
                    // stricter preflight key; fail-closed).
                    check_request_policy(initiator_url.as_ref(), &current, req_ctx.kind, method)?;
                    egress = self
                        .enforce_pna(
                            transport,
                            initiator_url.as_ref(),
                            &current,
                            req_ctx.kind,
                            &cur_method,
                            &cur_headers,
                            credentials_include,
                        )
                        .await?;
                    // Revalidation headers only apply to the original URL.
                    revalidate.clear();
                    continue;
                }
                if status == 304 && is_get {
                    // Revalidation hit: serve the stored body.
                    if let Some(cached) = self
                        .with_cache(context, |c| c.get_stale(&current.to_display(), &selecting_headers))
                    {
                        self.with_cache(context, |c| {
                            c.update_headers(&current.to_display(), headers.clone())
                        });
                        return Ok(HttpResponse {
                            status: cached.status,
                            headers,
                            body: cached.body,
                            final_url: current.to_display(),
                            from_cache: true,
                            // The served body is the cached one, so
                            // its version is the cached version —
                            // not the 304's (M59).
                            version: cached.version.clone(),
                            redirects: hops,
                        });
                    }
                    // No stored entry for a 304: treat as an error.
                    return Err(NetError::HttpStatus(304));
                }
                if !(200..300).contains(&status) {
                    if !raw {
                        return Err(NetError::HttpStatus(status));
                    }
                    // Raw fetch: a 4xx/5xx is a response, not an
                    // error — read the body (with the cap) and
                    // return it, without caching it.
                    let limit = self.config.max_body_bytes;
                    let limited = Limited::new(resp.into_body(), limit);
                    let collected = limited.collect().await.map_err(|e| {
                        let msg = e.to_string();
                        if msg.contains("length limit") || msg.contains("body is too large") {
                            NetError::BodyTooLarge { limit }
                        } else {
                            NetError::Io(msg)
                        }
                    })?;
                    let body = decode_content_encoding(
                        &mut headers,
                        collected.to_bytes().to_vec(),
                        limit,
                    )?;
                    return Ok(HttpResponse {
                        status,
                        headers,
                        body,
                        final_url: current.to_display(),
                        from_cache: false,
                        version,
                        redirects: hops,
                    });
                }
                // 2xx: read the body with the byte cap enforced while
                // streaming (never buffer past the limit).
                let limit = self.config.max_body_bytes;
                let limited = Limited::new(resp.into_body(), limit);
                let collected = limited.collect().await.map_err(|e| {
                    let msg = e.to_string();
                    if msg.contains("length limit") || msg.contains("body is too large") {
                        NetError::BodyTooLarge { limit }
                    } else {
                        NetError::Io(msg)
                    }
                })?;
                let body = decode_content_encoding(
                    &mut headers,
                    collected.to_bytes().to_vec(),
                    limit,
                )?;
                if use_cache {
                    let entry =
                        build_cached(status, headers.clone(), body.clone(), version.clone());
                    self.with_cache(context, |c| {
                        c.put(current.to_display(), entry, &selecting_headers)
                    });
                }
                return Ok(HttpResponse {
                    status,
                    headers,
                    body,
                    final_url: current.to_display(),
                    from_cache: false,
                    version,
                    redirects: hops,
                });
            }
        }
    }

    impl HttpClient for HyperClient {
        fn hsts_applies(&self, host: &str) -> bool {
            self.state.hsts_applies(host)
        }

        fn fetch(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError> {
            self.fetch_with_cache(context, url, true, false, &[], "GET", None, None, RequestContext::default())
        }

        fn fetch_no_cache(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError> {
            self.fetch_with_cache(context, url, false, false, &[], "GET", None, None, RequestContext::default())
        }

        fn fetch_raw(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError> {
            self.fetch_with_cache(context, url, true, true, &[], "GET", None, None, RequestContext::default())
        }

        fn fetch_with_headers(
            &mut self,
            context: &str,
            url: &str,
            headers: &[(String, String)],
        ) -> Result<HttpResponse, NetError> {
            self.fetch_with_cache(context, url, true, false, headers, "GET", None, None, RequestContext::default())
        }

        fn fetch_raw_with_headers(
            &mut self,
            context: &str,
            url: &str,
            headers: &[(String, String)],
        ) -> Result<HttpResponse, NetError> {
            self.fetch_with_cache(context, url, true, true, headers, "GET", None, None, RequestContext::default())
        }

        fn fetch_raw_with_headers_no_cache(
            &mut self,
            context: &str,
            url: &str,
            headers: &[(String, String)],
        ) -> Result<HttpResponse, NetError> {
            self.fetch_with_cache(context, url, false, true, headers, "GET", None, None, RequestContext::default())
        }

        /// M65: the method + body path (JS `fetch()` POST) — raw
        /// semantics (4xx/5xx are responses), cache bypassed for
        /// non-GET inside `fetch_async`. M140: threads the
        /// credentials channel through.
        fn fetch_raw_with_method(
            &mut self,
            context: &str,
            url: &str,
            method: &str,
            headers: &[(String, String)],
            body: Option<&[u8]>,
            credentials: Option<FetchCredentials>,
        ) -> Result<HttpResponse, NetError> {
            self.fetch_with_cache(context, url, true, true, headers, method, body, credentials, RequestContext::default())
        }

        /// M68: the method + body path with the cache bypassed
        /// (an auth retry on a cache-disabled tab). M140: threads
        /// the credentials channel through.
        fn fetch_raw_with_method_no_cache(
            &mut self,
            context: &str,
            url: &str,
            method: &str,
            headers: &[(String, String)],
            body: Option<&[u8]>,
            credentials: Option<FetchCredentials>,
        ) -> Result<HttpResponse, NetError> {
            self.fetch_with_cache(context, url, false, true, headers, method, body, credentials, RequestContext::default())
        }

        fn fetch_request(&mut self, req: &FetchRequest) -> Result<HttpResponse, NetError> {
            self.fetch_with_cache(&req.context, &req.url, req.use_cache, true, &req.headers, &req.method, req.body.as_deref(), req.credentials.clone(), req.req_ctx.clone())
        }

        /// Fork a second client sharing this one's cookie jars +
        /// HTTP caches (M46 preload, shape (a2)): a fresh
        /// current-thread runtime + a fresh connection pool, the
        /// SAME `Arc<ClientState>`. The fork runs on another
        /// thread while the original keeps serving the engine;
        /// bodies the fork fetches are visible to the original
        /// through the shared cache (and vice versa). The
        /// transport is deliberately NOT shared: the hyper pool
        /// is runtime-bound, and a fork reusing the original's
        /// pooled connections hangs until the total timeout
        /// (the M46 fork test failed exactly that way before
        /// this split).
        fn fork(&self) -> Result<Box<dyn HttpClient>, NetError> {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| NetError::Io(format!("cannot start runtime: {e}")))?;
            Ok(Box::new(HyperClient {
                runtime,
                state: Arc::clone(&self.state),
                transport: Arc::new(HyperTransport::new(self.state.config.connect_timeout)),
            }))
        }

        /// Concurrent batch fetch (M44): the unique (context,
        /// url) pairs run as tasks inside ONE `block_on` on the
        /// existing current-thread runtime — I/O concurrency
        /// without a thread, and the engine's synchronous
        /// boundary is untouched. A `Semaphore` caps in-flight
        /// fetches at `MAX_CONCURRENT_FETCHES`; each task gets
        /// its own total timeout, same as a single fetch.
        /// Identical pairs are deduplicated pre-flight (plan §3
        /// Phase B): fetched once, the response cloned into each
        /// duplicate slot. Results are reassembled in INPUT
        /// order. Redirects stay per-fetch (inside
        /// `fetch_async`); caps stay per-resource (the loader's
        /// `finish()` enforces them after, exactly as in the
        /// sequential path).
        fn fetch_many(&mut self, requests: &[FetchRequest]) -> Vec<Result<HttpResponse, NetError>> {
            use futures_util::future::join_all;
            use std::collections::HashMap as DedupMap;
            // 1. Dedup pre-flight.
            let mut unique: Vec<&FetchRequest> = Vec::new();
            let mut index_of: DedupMap<&FetchRequest, usize> = DedupMap::new();
            let mut slots: Vec<usize> = Vec::with_capacity(requests.len());
            for req in requests {
                let idx = *index_of.entry(req).or_insert_with(|| {
                    unique.push(req);
                    unique.len() - 1
                });
                slots.push(idx);
            }
            // 2. One block_on; shared `&ClientState` (interior
            //    Mutexes, never held across `.await`) + the
            //    client's transport (pool shared across the
            //    tasks of THIS batch — never across runtimes).
            let total = self.state.config.total_timeout;
            let HyperClient { runtime, state, transport } = self;
            let state: &ClientState = state;
            // Shared reborrow: one `&Arc` copy per task closure
            // (a `&mut` could move into only one).
            let transport: &Arc<dyn Transport> = transport;
            let results = runtime.block_on(async {
                let semaphore =
                    std::sync::Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_FETCHES));
                let futs = unique.iter().map(|req| {
                    let semaphore = semaphore.clone();
                    let context = req.context.clone();
                    let url = req.url.clone();
                    // M50: a batch entry carries its own headers
                    // (continue override) and cache mode
                    // (`setCacheDisabled`); `fetch_async` takes
                    // both, so the batch honours them per request.
                    // Dedup keys on the whole `FetchRequest`, so
                    // two entries that differ only in headers or
                    // cache mode are fetched separately.
                    let headers = req.headers.clone();
                    let use_cache = req.use_cache;
                    // M65: the batch entry's own method + body
                    // (`fetch_async` takes both, so the batch
                    // honours them per request). Dedup keys on
                    // the whole `FetchRequest`, so entries that
                    // differ in method or body are fetched
                    // separately.
                    let method = req.method.clone();
                    let body = req.body.clone();
                    // M142: the batch entry's credentials channel
                    // (module fetches) — `fetch_async` applies
                    // the per-hop cookie rule and sends `Origin`
                    // on cross-origin hops for it.
                    let credentials = req.credentials.clone();
                    let req_ctx = req.req_ctx.clone();
                    async move {
                        let _permit = semaphore
                            .acquire()
                            .await
                            .expect("semaphore closes only when dropped; tasks hold clones");
                        match tokio::time::timeout(
                            total,
                            state.fetch_async(transport, &context, &url, use_cache, true, &headers, &method, body.as_deref(), credentials, &req_ctx),
                        )
                        .await
                        {
                            Ok(result) => result,
                            Err(_) => Err(NetError::Timeout),
                        }
                    }
                });
                join_all(futs).await
            });
            // 3. Input order (duplicates share the cloned result).
            slots.into_iter().map(|idx| results[idx].clone()).collect()
        }

        fn config(&self) -> &NetConfig {
            &self.state.config
        }

        /// Summed across ALL contexts (M42): the per-context
        /// entries and bytes, added up.
        fn cache_stats(&self) -> (usize, usize) {
            let cache = ClientState::lock(&self.state.cache);
            cache
                .values()
                .fold((0, 0), |(n, b), c| (n + c.len(), b + c.bytes()))
        }

        /// Summed across ALL contexts (M42).
        fn cookie_count(&self) -> usize {
            let jars = ClientState::lock(&self.state.cookies);
            jars.values().map(|jar| jar.count()).sum()
        }

        fn clear_data(&mut self) {
            for cache in ClientState::lock(&self.state.cache).values_mut() {
                cache.clear();
            }
            for jar in ClientState::lock(&self.state.cookies).values_mut() {
                jar.clear();
            }
        }

        fn clear_cache_for_context(&mut self, context: &str) {
            // `get_mut`, not `with_cache`: clearing a context that
            // never fetched must not CREATE an empty cache entry.
            if let Some(cache) = ClientState::lock(&self.state.cache).get_mut(context) {
                cache.clear();
            }
        }

        fn cookies_for_context(&self, context: &str) -> Vec<CookieView> {
            let jars = ClientState::lock(&self.state.cookies);
            match jars.get(context) {
                Some(jar) => jar.list(),
                None => Vec::new(),
            }
        }

        fn cookie_header_for_ws(
            &self,
            context: &str,
            ws_url: &str,
            doc_url: Option<&str>,
        ) -> Option<String> {
            // Jar matching speaks http(s); ws/wss map onto it
            // (Secure cookies only over wss).
            let http_url = if let Some(rest) = ws_url.strip_prefix("wss://") {
                format!("https://{rest}")
            } else if let Some(rest) = ws_url.strip_prefix("ws://") {
                format!("http://{rest}")
            } else {
                return None;
            };
            let parsed = parse_http_url(&http_url).ok()?;
            let site_host = doc_url
                .and_then(|u| parse_http_url(u).ok())
                .map(|u| u.host);
            self.state.with_cookies(context, |j| {
                j.header_for_ctx(&parsed, site_host.as_deref(), false, "GET")
            })
        }

        fn document_cookie(&self, context: &str, url: &str) -> String {
            let Ok(parsed) = parse_http_url(url) else {
                return String::new();
            };
            self.state
                .with_cookies(context, |j| j.document_cookie(&parsed))
        }

        fn set_document_cookie(&self, context: &str, url: &str, value: &str) {
            let Ok(parsed) = parse_http_url(url) else {
                return;
            };
            self.state
                .with_cookies(context, |j| j.store_document(value, &parsed));
        }

        fn set_cookies_for_context(&mut self, context: &str, cookies: Vec<CookieInput>) {
            let mut jars = ClientState::lock(&self.state.cookies);
            let jar = jars.entry(context.to_string()).or_default();
            for cookie in cookies {
                jar.set(cookie);
            }
        }

        fn clear_cookies_for_context(&mut self, context: &str) {
            let mut jars = ClientState::lock(&self.state.cookies);
            if let Some(jar) = jars.get_mut(context) {
                jar.clear();
            }
        }

        fn delete_cookies_for_context(
            &mut self,
            context: &str,
            name: Option<&str>,
            domain: Option<&str>,
            path: Option<&str>,
        ) {
            let mut jars = ClientState::lock(&self.state.cookies);
            if let Some(jar) = jars.get_mut(context) {
                jar.remove(name, domain, path);
            }
        }

        fn drop_context(&mut self, context: &str) {
            ClientState::lock(&self.state.cookies).remove(context);
            ClientState::lock(&self.state.cache).remove(context);
        }
    }
}

#[cfg(feature = "network")]
pub use net::{HyperClient, HyperTransport, Transport};

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "network")]
    use std::sync::Arc;

    #[test]
    fn null_client_always_fails_offline() {
        let mut client = NullClient::new();
        let err = client.fetch("default", "https://example.com/").unwrap_err();
        assert_eq!(err, NetError::Io("networking disabled".to_string()));
        assert_eq!(client.cache_stats(), (0, 0));
        assert_eq!(client.cookie_count(), 0);
    }

    #[test]
    fn config_defaults_are_sane() {
        let config = NetConfig::default();
        assert_eq!(config.max_redirects, 20);
        assert_eq!(config.max_body_bytes, 32 * 1024 * 1024);
        assert!(config.user_agent.starts_with("Veyra/"));
        // M134: the wire UA is the single shared const — the same
        // string `navigator.userAgent` exposes to pages.
        assert_eq!(config.user_agent, VEYRA_USER_AGENT);
    }

    #[test]
    fn m201_mixed_content_and_pna_policy() {
        use crate::redirect::parse_http_url;
        let https = parse_http_url("https://public.example/page").unwrap();
        let http = parse_http_url("http://other.example/x.js").unwrap();
        let loop_http = parse_http_url("http://127.0.0.1:8080/x.js").unwrap();
        assert!(check_request_policy(Some(&https), &http, RequestKind::Subresource, "GET").is_err());
        assert!(check_request_policy(Some(&https), &http, RequestKind::TopNavigation, "GET").is_ok());
        assert!(check_request_policy(Some(&https), &http, RequestKind::TopNavigation, "POST").is_err());
        // Public https -> loopback http: mixed-EXEMPT
        // (potentially trustworthy). M202: PNA is no longer
        // decided here — `enforce_pna` resolves + preflights
        // (integration tests in tests/pna.rs). The pure
        // decision pieces are asserted below.
        assert!(check_request_policy(Some(&https), &loop_http, RequestKind::Subresource, "GET").is_ok());
        let local_https = parse_http_url("https://127.0.0.1:9443/").unwrap();
        assert!(check_request_policy(Some(&local_https), &loop_http, RequestKind::Subresource, "GET").is_ok());
        assert!(check_request_policy(None, &loop_http, RequestKind::Fetch, "GET").is_ok());
        // PNA decision: public -> loopback/private needs a
        // preflight; private -> private and loopback ->
        // anywhere do not; private -> loopback does.
        let addr = |s: &str| s.parse::<std::net::SocketAddr>().unwrap();
        assert!(pna_preflight_needed(AddressSpace::Public, &[addr("127.0.0.1:80")]));
        assert!(pna_preflight_needed(AddressSpace::Public, &[addr("192.168.1.1:80")]));
        assert!(pna_preflight_needed(AddressSpace::Public, &[addr("8.8.8.8:80"), addr("10.0.0.1:80")]));
        assert!(!pna_preflight_needed(AddressSpace::Public, &[addr("8.8.8.8:80")]));
        assert!(!pna_preflight_needed(AddressSpace::Private, &[addr("192.168.1.1:80")]));
        assert!(pna_preflight_needed(AddressSpace::Private, &[addr("127.0.0.1:80")]));
        assert!(!pna_preflight_needed(AddressSpace::Loopback, &[addr("127.0.0.1:80")]));
        // Kinds: top-level GET exempt, form POST not.
        assert!(!pna_applies(RequestKind::TopNavigation, "GET"));
        assert!(pna_applies(RequestKind::TopNavigation, "POST"));
        assert!(pna_applies(RequestKind::Subresource, "GET"));
        assert!(pna_applies(RequestKind::Fetch, "GET"));
        assert!(pna_applies(RequestKind::FrameNavigation, "GET"));
    }

    #[test]
    fn m202_address_space_classification() {
        let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
        assert_eq!(address_space_of_ip(ip("127.0.0.1")), AddressSpace::Loopback);
        assert_eq!(address_space_of_ip(ip("127.5.0.9")), AddressSpace::Loopback);
        assert_eq!(address_space_of_ip(ip("::1")), AddressSpace::Loopback);
        assert_eq!(address_space_of_ip(ip("::ffff:127.0.0.1")), AddressSpace::Loopback);
        assert_eq!(address_space_of_ip(ip("64:ff9b::a9fe:101")), AddressSpace::Private);
        for private in [
            "10.0.0.1", "172.16.0.1", "172.31.255.1", "192.168.0.1",
            "169.254.1.1", "100.64.0.1", "100.127.0.1", "0.0.0.0",
            "198.18.0.1", "240.0.0.1", "255.255.255.255",
            "fc00::1", "fd12::1", "fe80::1", "fec0::1", "::",
            "::ffff:192.168.1.1",
        ] {
            assert_eq!(
                address_space_of_ip(ip(private)),
                AddressSpace::Private,
                "{private}"
            );
        }
        for public in ["8.8.8.8", "1.1.1.1", "172.32.0.1", "100.128.0.1", "2606:4700::1"] {
            assert_eq!(
                address_space_of_ip(ip(public)),
                AddressSpace::Public,
                "{public}"
            );
        }
        assert_eq!(address_space_of_host("localhost"), Some(AddressSpace::Loopback));
        assert_eq!(address_space_of_host("dev.localhost"), Some(AddressSpace::Loopback));
        assert_eq!(address_space_of_host("printer.local"), Some(AddressSpace::Private));
        assert_eq!(address_space_of_host("example.com"), None);
        assert!(is_private_host("127.0.0.1"));
        assert!(!is_private_host("example.com"));
    }

    #[test]
    fn m202_site_of_host_public_suffix() {
        // co.id / co.uk: registrable = suffix + one label.
        assert_eq!(site_of_host("www.example.co.id"), "example.co.id");
        assert_eq!(site_of_host("example.co.id"), "example.co.id");
        assert_ne!(site_of_host("a.co.id"), site_of_host("b.co.id"));
        assert_eq!(site_of_host("a.b.example.co.uk"), "example.co.uk");
        assert_ne!(site_of_host("a.co.uk"), site_of_host("b.co.uk"));
        assert_eq!(site_of_host("shop.example.com.au"), "example.com.au");
        // Private suffix tenants are separate sites.
        assert_ne!(site_of_host("alice.github.io"), site_of_host("bob.github.io"));
        assert_eq!(site_of_host("www.alice.github.io"), "alice.github.io");
        // Plain + IP + single label unchanged.
        assert_eq!(site_of_host("sub.example.com"), "example.com");
        assert_eq!(site_of_host("127.0.0.1"), "127.0.0.1");
        assert_eq!(site_of_host("localhost"), "localhost");
        assert_eq!(site_of_host("EXAMPLE.COM."), "example.com");
    }

    #[cfg(feature = "network")]
    mod net_tests {
        use super::*;
        use bytes::Bytes;
        use http::Request;
        use http_body_util::Full;
        use hyper::body::Incoming;
        use hyper::Response;
        use std::pin::Pin;

        /// A transport that always fails: proves `with_transport`
        /// actually routes requests through the injected transport.
        struct FailTransport;
        impl Transport for FailTransport {
            fn send(
                &self,
                _req: Request<Full<Bytes>>,
                _policy: &EgressPolicy,
            ) -> Pin<Box<dyn std::future::Future<Output = Result<Response<Incoming>, NetError>> + Send + '_>>
            {
                Box::pin(async { Err(NetError::Connect("boom".to_string())) })
            }
        }

        #[test]
        fn injected_transport_is_used() {
            let mut client = HyperClient::with_transport(
                NetConfig::default(),
                Arc::new(FailTransport),
            )
            .unwrap();
            let err = client.fetch("default", "https://example.com/").unwrap_err();
            assert_eq!(err, NetError::Connect("boom".to_string()));
        }

        /// M123: fails the first `fail_times` sends with a canned
        /// `NetError`, then delegates to a real `HyperTransport`
        /// pointed at a local server — so a retried fetch can
        /// actually succeed and return a real `Response<Incoming>`
        /// (the trait's body type cannot be faked without a
        /// socket). The attempt count is shared so the test can
        /// assert exactly-once.
        struct FlakyTransport {
            fail_times: usize,
            fail_with: NetError,
            attempts: Arc<std::sync::atomic::AtomicUsize>,
            inner: HyperTransport,
        }

        impl FlakyTransport {
            fn new(fail_times: usize, fail_with: NetError) -> Self {
                FlakyTransport {
                    fail_times,
                    fail_with,
                    attempts: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                    inner: HyperTransport::new(Duration::from_secs(10)),
                }
            }
        }

        impl Transport for FlakyTransport {
            fn send(
                &self,
                req: Request<Full<Bytes>>,
                policy: &EgressPolicy,
            ) -> Pin<Box<dyn std::future::Future<Output = Result<Response<Incoming>, NetError>> + Send + '_>>
            {
                let policy = policy.clone();
                let attempt = self
                    .attempts
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                    + 1;
                if attempt <= self.fail_times {
                    let err = self.fail_with.clone();
                    return Box::pin(async move { Err(err) });
                }
                self.inner.send(req, &policy)
            }
        }

        #[test]
        fn retry_once_get_connect_then_succeeds() {
            // (a) M123: GET, first send `Connect` → fetch succeeds,
            // exactly 2 attempts.
            let server = SlowServer::start(Duration::from_millis(0));
            let flaky = Arc::new(FlakyTransport::new(
                1,
                NetError::Connect("boom".to_string()),
            ));
            let attempts = Arc::clone(&flaky.attempts);
            let mut client =
                HyperClient::with_transport(NetConfig::default(), flaky).unwrap();
            let resp = client.fetch("default", &server.url("/")).unwrap();
            assert_eq!(resp.status, 200);
            assert_eq!(resp.body.as_slice(), b"ok");
            assert_eq!(
                attempts.load(std::sync::atomic::Ordering::SeqCst),
                2
            );
        }

        #[test]
        fn retry_once_stops_after_second_connect_failure() {
            // (b) M123: GET, first TWO sends `Connect` → the
            // original error, exactly 2 attempts (no third).
            let server = SlowServer::start(Duration::from_millis(0));
            let flaky = Arc::new(FlakyTransport::new(
                2,
                NetError::Connect("boom".to_string()),
            ));
            let attempts = Arc::clone(&flaky.attempts);
            let mut client =
                HyperClient::with_transport(NetConfig::default(), flaky).unwrap();
            let err = client.fetch("default", &server.url("/")).unwrap_err();
            assert_eq!(err, NetError::Connect("boom".to_string()));
            assert_eq!(
                attempts.load(std::sync::atomic::Ordering::SeqCst),
                2
            );
        }

        #[test]
        fn no_retry_on_tls_error() {
            // (c) M123: GET, first send `Tls` → the error, exactly
            // 1 attempt (the predicate never retries TLS).
            let server = SlowServer::start(Duration::from_millis(0));
            let flaky = Arc::new(FlakyTransport::new(
                1,
                NetError::Tls("tls boom".to_string()),
            ));
            let attempts = Arc::clone(&flaky.attempts);
            let mut client =
                HyperClient::with_transport(NetConfig::default(), flaky).unwrap();
            let err = client.fetch("default", &server.url("/")).unwrap_err();
            assert_eq!(err, NetError::Tls("tls boom".to_string()));
            assert_eq!(
                attempts.load(std::sync::atomic::Ordering::SeqCst),
                1
            );
        }

        #[test]
        fn no_retry_on_post() {
            // (d) M123: POST, first send `Connect` → the error,
            // exactly 1 attempt (a retried POST could
            // double-submit, M65).
            let server = SlowServer::start(Duration::from_millis(0));
            let flaky = Arc::new(FlakyTransport::new(
                1,
                NetError::Connect("boom".to_string()),
            ));
            let attempts = Arc::clone(&flaky.attempts);
            let mut client =
                HyperClient::with_transport(NetConfig::default(), flaky).unwrap();
            let err = client
                .fetch_raw_with_method(
                    "default",
                    &server.url("/"),
                    "POST",
                    &[],
                    Some(b"hello=world"),
                    None,
                )
                .unwrap_err();
            assert_eq!(err, NetError::Connect("boom".to_string()));
            assert_eq!(
                attempts.load(std::sync::atomic::Ordering::SeqCst),
                1
            );
        }

        #[test]
        fn invalid_urls_and_schemes_fail_before_network() {
            let mut client = HyperClient::with_transport(
                NetConfig::default(),
                Arc::new(FailTransport),
            )
            .unwrap();
            assert!(matches!(
                client.fetch("default", "not a url").unwrap_err(),
                NetError::InvalidUrl(_)
            ));
            assert_eq!(
                client.fetch("default", "ftp://example.com/").unwrap_err(),
                NetError::UnsupportedScheme("ftp".to_string())
            );
        }

        /// Local slow server for the `fetch_many` tests (M44):
        /// thread per connection, keep-alive loop (bench.rs
        /// pattern). Every request sleeps `delay` before answering
        /// 200 with a tiny body. Tracks in-flight requests (max),
        /// total hits, and a log of (path, had-cookie-header) for
        /// the cookie-isolation test. `/set` answers with
        /// `Set-Cookie: m44=1`.
        struct SlowServer {
            port: u16,
            hits: Arc<AtomicUsize>,
            max_in_flight: Arc<AtomicUsize>,
            log: Arc<std::sync::Mutex<Vec<(String, bool)>>>,
        }

        impl SlowServer {
            fn start(delay: Duration) -> SlowServer {
                use std::io::{Read, Write};
                use std::net::TcpListener;
                use std::sync::atomic::AtomicUsize;
                let hits = Arc::new(AtomicUsize::new(0));
                let in_flight = Arc::new(AtomicUsize::new(0));
                let max_in_flight = Arc::new(AtomicUsize::new(0));
                let log: Arc<std::sync::Mutex<Vec<(String, bool)>>> =
                    Arc::new(std::sync::Mutex::new(Vec::new()));
                let listener = TcpListener::bind("127.0.0.1:0").expect("slow server bind");
                let port = listener.local_addr().expect("slow server addr").port();
                let hits_t = hits.clone();
                let in_flight_t = in_flight.clone();
                let max_t = max_in_flight.clone();
                let log_t = log.clone();
                std::thread::spawn(move || {
                    for stream in listener.incoming() {
                        let Ok(mut stream) = stream else { continue };
                        let _ = stream.set_nodelay(true);
                        let hits_c = hits_t.clone();
                        let in_flight_c = in_flight_t.clone();
                        let max_c = max_t.clone();
                        let log_c = log_t.clone();
                        std::thread::spawn(move || {
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                            let mut buf = [0u8; 4096];
                            loop {
                                match stream.read(&mut buf) {
                                    Ok(0) | Err(_) => break,
                                    Ok(n) => {
                                        let text = String::from_utf8_lossy(&buf[..n]);
                                        let mut lines = text.lines();
                                        let first = lines.next().unwrap_or("");
                                        let path = first
                                            .split_whitespace()
                                            .nth(1)
                                            .unwrap_or("/")
                                            .to_string();
                                        let had_cookie = text
                                            .lines()
                                            .any(|l| l.to_ascii_lowercase().starts_with("cookie:"));
                                        let cur = in_flight_c.fetch_add(1, Ordering::SeqCst) + 1;
                                        max_c.fetch_max(cur, Ordering::SeqCst);
                                        hits_c.fetch_add(1, Ordering::SeqCst);
                                        log_c
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .push((path.clone(), had_cookie));
                                        std::thread::sleep(delay);
                                        let (status, extra, body): (&str, &str, &[u8]) =
                                            if path == "/set" {
                                                (
                                                    "200 OK",
                                                    "set-cookie: m44=1; Path=/\r\ncache-control: no-store\r\n",
                                                    b"set" as &[u8],
                                                )
                                            } else if path == "/cache" {
                                                // M46: cacheable (max-age=60) so the
                                                // fork test can prove the shared cache.
                                                (
                                                    "200 OK",
                                                    "cache-control: max-age=60\r\n",
                                                    b"cached" as &[u8],
                                                )
                                            } else {
                                                (
                                                    "200 OK",
                                                    "cache-control: no-store\r\n",
                                                    b"ok" as &[u8],
                                                )
                                            };
                                        let resp = format!(
                                            "HTTP/1.1 {status}\r\n{extra}content-length: {}\r\nconnection: keep-alive\r\n\r\n",
                                            body.len()
                                        );
                                        let mut out = resp.into_bytes();
                                        out.extend_from_slice(body);
                                        let _ = stream.write_all(&out);
                                        let _ = stream.flush();
                                        in_flight_c.fetch_sub(1, Ordering::SeqCst);
                                    }
                                }
                            }
                        });
                    }
                });
                SlowServer {
                    port,
                    hits,
                    max_in_flight,
                    log,
                }
            }

            fn url(&self, path: &str) -> String {
                format!("http://127.0.0.1:{}/{}", self.port, path.trim_start_matches('/'))
            }
        }

        /// M65: records every request's (method, path,
        /// content-type, body) and echoes the body back with a
        /// cacheable response (`max-age=60`) — so a GET would be
        /// served from cache on repeat, while a POST must hit the
        /// server every time (POST never reads or writes the
        /// cache). Reads the request with real HTTP/1.1 framing
        /// (Content-Length, or chunked) instead of one blind
        /// 4 KiB read, so bodies larger than one read still land
        /// whole.
        struct EchoServer {
            port: u16,
            hits: Arc<AtomicUsize>,
            log: Arc<std::sync::Mutex<Vec<(String, String, String, Vec<u8>)>>>,
        }

        impl EchoServer {
            fn start() -> EchoServer {
                use std::io::{Read, Write};
                use std::net::TcpListener;
                let hits = Arc::new(AtomicUsize::new(0));
                let log: Arc<std::sync::Mutex<Vec<(String, String, String, Vec<u8>)>>> =
                    Arc::new(std::sync::Mutex::new(Vec::new()));
                let listener = TcpListener::bind("127.0.0.1:0").expect("echo server bind");
                let port = listener.local_addr().expect("echo server addr").port();
                let hits_t = hits.clone();
                let log_t = log.clone();
                std::thread::spawn(move || {
                    for stream in listener.incoming() {
                        let Ok(mut stream) = stream else { continue };
                        let _ = stream.set_nodelay(true);
                        let hits_c = hits_t.clone();
                        let log_c = log_t.clone();
                        std::thread::spawn(move || {
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                            let mut buf: Vec<u8> = Vec::new();
                            let mut tmp = [0u8; 4096];
                            loop {
                                // Read until the header block ends.
                                let header_end = loop {
                                    match buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                        Some(p) => break p + 4,
                                        None => match stream.read(&mut tmp) {
                                            Ok(0) | Err(_) => return,
                                            Ok(n) => buf.extend_from_slice(&tmp[..n]),
                                        },
                                    }
                                };
                                let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                                let mut lines = head.lines();
                                let first = lines.next().unwrap_or("");
                                let mut parts = first.split_whitespace();
                                let method = parts.next().unwrap_or("").to_string();
                                let path = parts.next().unwrap_or("/").to_string();
                                let mut content_length = 0usize;
                                let mut content_type = String::new();
                                let mut chunked = false;
                                for line in lines {
                                    // Match the name case-insensitively
                                    // but take the VALUE from the
                                    // original line — header values are
                                    // case-sensitive (`UTF-8` != `utf-8`).
                                    let Some(colon) = line.find(':') else { continue };
                                    let name = line[..colon].trim().to_ascii_lowercase();
                                    let value = line[colon + 1..].trim();
                                    if name == "content-length" {
                                        content_length = value.parse().unwrap_or(0);
                                    } else if name == "content-type" {
                                        content_type = value.to_string();
                                    } else if name == "transfer-encoding"
                                        && value.to_ascii_lowercase().contains("chunked")
                                    {
                                        chunked = true;
                                    }
                                }
                                // Read the body: chunked, or exactly
                                // Content-Length bytes (0 for a GET).
                                let mut body: Vec<u8> = Vec::new();
                                let mut rest = buf.split_off(header_end);
                                if chunked {
                                    loop {
                                        // One chunk-size line.
                                        let line_end = loop {
                                            match rest.windows(2).position(|w| w == b"\r\n") {
                                                Some(p) => break p,
                                                None => match stream.read(&mut tmp) {
                                                    Ok(0) | Err(_) => return,
                                                    Ok(n) => rest.extend_from_slice(&tmp[..n]),
                                                },
                                            }
                                        };
                                        let size_line =
                                            String::from_utf8_lossy(&rest[..line_end]).into_owned();
                                        let size = usize::from_str_radix(
                                            size_line.trim().split(';').next().unwrap_or("0"),
                                            16,
                                        )
                                        .unwrap_or(0);
                                        rest.drain(..line_end + 2);
                                        if size == 0 {
                                            break;
                                        }
                                        while rest.len() < size + 2 {
                                            match stream.read(&mut tmp) {
                                                Ok(0) | Err(_) => return,
                                                Ok(n) => rest.extend_from_slice(&tmp[..n]),
                                            }
                                        }
                                        body.extend_from_slice(&rest[..size]);
                                        rest.drain(..size + 2);
                                    }
                                } else {
                                    while rest.len() < content_length {
                                        match stream.read(&mut tmp) {
                                            Ok(0) | Err(_) => return,
                                            Ok(n) => rest.extend_from_slice(&tmp[..n]),
                                        }
                                    }
                                    body.extend_from_slice(&rest[..content_length]);
                                    rest.drain(..content_length);
                                }
                                buf = rest;
                                hits_c.fetch_add(1, Ordering::SeqCst);
                                log_c
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .push((method, path, content_type, body.clone()));
                                let resp = format!(
                                    "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncache-control: max-age=60\r\ncontent-length: {}\r\nconnection: keep-alive\r\n\r\n",
                                    body.len()
                                );
                                let mut out = resp.into_bytes();
                                out.extend_from_slice(&body);
                                if stream.write_all(&out).is_err() {
                                    return;
                                }
                                let _ = stream.flush();
                            }
                        });
                    }
                });
                EchoServer { port, hits, log }
            }

            fn url(&self, path: &str) -> String {
                format!("http://127.0.0.1:{}/{}", self.port, path.trim_start_matches('/'))
            }
        }

        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};

        /// M44: 12 distinct slow URLs finish in ~2 waves, not
        /// 12 sequential round trips — and never more than 6 in
        /// flight. Sequential would be 12 × 150 ms = 1_800 ms;
        /// the bound below (1_200 ms) leaves 3–4× headroom over
        /// the ~300 ms ideal while staying well under sequential.
        #[test]
        fn fetch_many_runs_concurrently_and_caps_at_six() {
            let server = SlowServer::start(Duration::from_millis(150));
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let reqs: Vec<FetchRequest> = (0..12)
                .map(|i| FetchRequest::new("default", server.url(&format!("/r{i}"))))
                .collect();
            let started = Instant::now();
            let results = client.fetch_many(&reqs);
            let elapsed = started.elapsed();
            assert_eq!(results.len(), 12);
            assert!(results.iter().all(|r| r.is_ok()), "all fetch: {results:?}");
            assert_eq!(server.hits.load(Ordering::SeqCst), 12, "server saw all 12");
            let max = server.max_in_flight.load(Ordering::SeqCst);
            assert!(max > 1, "actually concurrent: max in flight {max}");
            assert!(max <= 6, "cap respected: max in flight {max}");
            assert!(
                elapsed < Duration::from_millis(1200),
                "concurrent, not sequential: {elapsed:?} for 12 x 150ms"
            );
        }

        /// M44: cookies set in context "a" are never sent in
        /// context "b" through the concurrent path, and each
        /// context still gets its own cookies.
        #[test]
        fn fetch_many_isolates_cookies_per_context() {
            let server = SlowServer::start(Duration::from_millis(0));
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let set = FetchRequest::new("a", server.url("/set"));
            let check_a = FetchRequest::new("a", server.url("/check"));
            let check_b = FetchRequest::new("b", server.url("/check"));
            assert!(client.fetch_many(std::slice::from_ref(&set))[0].is_ok());
            assert!(client.fetch_many(std::slice::from_ref(&check_a))[0].is_ok());
            assert!(client.fetch_many(std::slice::from_ref(&check_b))[0].is_ok());
            let log = server.log.lock().unwrap_or_else(|e| e.into_inner());
            let checks: Vec<bool> = log
                .iter()
                .filter(|(p, _)| p == "/check")
                .map(|(_, had)| *had)
                .collect();
            assert_eq!(checks, [true, false], "a sends its cookie, b sends none: {log:?}");
        }

        /// M46: a forked client shares the cookie jar + HTTP cache
        /// with the original, across threads. The fork fetches on
        /// another thread; the original then serves the same URL
        /// from the shared cache (no second server hit) and sees
        /// the fork's cookies — and the fork sees cookies the
        /// original set.
        #[test]
        fn fork_shares_cache_and_cookies_across_threads() {
            let server = SlowServer::start(Duration::from_millis(0));
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            // Cache: the fork fetches /cache on a thread; the
            // original serves it from the shared cache.
            let cache_url = server.url("/cache");
            let mut forked = client.fork().unwrap();
            let url_t = cache_url.clone();
            let joined =
                std::thread::spawn(move || forked.fetch_raw("default", &url_t));
            let resp = joined.join().expect("fork thread").expect("fork fetch");
            assert_eq!(resp.status, 200);
            assert_eq!(server.hits.load(Ordering::SeqCst), 1);
            let cached = client
                .fetch_raw("default", &cache_url)
                .expect("cached fetch");
            assert!(cached.from_cache, "served from the shared cache");
            assert_eq!(
                server.hits.load(Ordering::SeqCst),
                1,
                "no second server hit"
            );
            // Cookies: the fork sets one via /set; the original
            // sees it (and sends it on the next request).
            let set_url = server.url("/set");
            let mut forked2 = client.fork().unwrap();
            let set_t = set_url.clone();
            let joined2 =
                std::thread::spawn(move || forked2.fetch_raw("default", &set_t));
            let _ = joined2
                .join()
                .expect("fork thread")
                .expect("fork set-cookie fetch");
            assert!(
                client.cookie_count() >= 1,
                "fork's cookie visible to the original"
            );
            let _ = client
                .fetch_raw("default", &server.url("/check"))
                .expect("check fetch");
            let had_cookie = {
                let log = server.log.lock().unwrap_or_else(|e| e.into_inner());
                log.iter()
                    .find(|(p, _)| p == "/check")
                    .expect("/check logged")
                    .1
            };
            assert!(had_cookie, "original sends the fork's cookie");
            // Reverse direction: a fork sees cookies the original set.
            let mut forked3 = client.fork().unwrap();
            let check2 = server.url("/check2");
            let check_t = check2.clone();
            let joined3 =
                std::thread::spawn(move || forked3.fetch_raw("default", &check_t));
            let _ = joined3
                .join()
                .expect("fork thread")
                .expect("fork check fetch");
            let had_cookie2 = {
                let log = server.log.lock().unwrap_or_else(|e| e.into_inner());
                log.iter()
                    .find(|(p, _)| p == "/check2")
                    .expect("/check2 logged")
                    .1
            };
            assert!(had_cookie2, "fork sends the original's cookie");
        }

        /// M44: one bad URL does not fail the batch, and results
        /// stay in input order.
        #[test]
        fn fetch_many_reports_per_resource_errors() {
            let server = SlowServer::start(Duration::from_millis(0));
            // A port nothing listens on (bind then drop it).
            let dead_port = {
                let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
                l.local_addr().unwrap().port()
            };
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let reqs = vec![
                FetchRequest::new("default", server.url("/ok")),
                FetchRequest::new(
                    "default",
                    format!("http://127.0.0.1:{dead_port}/gone"),
                ),
                FetchRequest::new("default", server.url("/ok2")),
            ];
            let results = client.fetch_many(&reqs);
            assert_eq!(results.len(), 3);
            assert!(results[0].is_ok(), "first ok: {:?}", results[0]);
            assert!(results[1].is_err(), "second errors: {:?}", results[1]);
            assert!(results[2].is_ok(), "third ok: {:?}", results[2]);
        }

        /// M44: identical (context, url) pairs are fetched once
        /// (pre-flight dedup) and the response cloned into each
        /// duplicate slot, in input order.
        #[test]
        fn fetch_many_dedupes_identical_pairs() {
            let server = SlowServer::start(Duration::from_millis(0));
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let dup = FetchRequest::new("default", server.url("/dup"));
            let other = FetchRequest::new("default", server.url("/other"));
            let results = client.fetch_many(&[dup.clone(), other, dup]);
            assert_eq!(results.len(), 3);
            assert!(results.iter().all(|r| r.is_ok()), "{results:?}");
            assert_eq!(results[0].as_ref().unwrap().body, b"ok");
            assert_eq!(results[2].as_ref().unwrap().body, b"ok");
            assert_eq!(results[0].as_ref().unwrap().body, results[2].as_ref().unwrap().body);
            let dups = server
                .log
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .filter(|(p, _)| p == "/dup")
                .count();
            assert_eq!(dups, 1, "server saw /dup once");
        }

        /// M65: a POST really sends its method + body, and never
        /// touches the cache — two identical POSTs hit the server
        /// twice, and a GET afterwards still goes to the network
        /// (the POSTs wrote nothing to the cache).
        #[test]
        fn fetch_raw_with_method_posts_body_and_never_caches() {
            let server = EchoServer::start();
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let url = server.url("/echo");
            let headers = vec![(
                "content-type".to_string(),
                "text/plain;charset=UTF-8".to_string(),
            )];
            for _ in 0..2 {
                let resp = client
                    .fetch_raw_with_method("default", &url, "POST", &headers, Some(b"hello=world"), None)
                    .unwrap();
                assert_eq!(resp.status, 200);
                assert_eq!(resp.body, b"hello=world");
                assert!(!resp.from_cache, "a POST is never served from cache");
            }
            assert_eq!(
                server.hits.load(Ordering::SeqCst),
                2,
                "POST is never cached: two POSTs, two hits"
            );
            {
                let seen = server.log.lock().unwrap_or_else(|e| e.into_inner());
                assert_eq!(seen.len(), 2);
                for (method, path, content_type, body) in seen.iter() {
                    assert_eq!(method, "POST");
                    assert_eq!(path, "/echo");
                    assert_eq!(content_type, "text/plain;charset=UTF-8");
                    assert_eq!(body, b"hello=world");
                }
            }
            // The POSTs wrote nothing to the cache: a GET still
            // reaches the server (and then caches, as usual).
            let get = client.fetch("default", &url).unwrap();
            assert!(!get.from_cache);
            assert_eq!(server.hits.load(Ordering::SeqCst), 3);
            let cached = client.fetch("default", &url).unwrap();
            assert!(cached.from_cache, "the GET cached normally");
            assert_eq!(server.hits.load(Ordering::SeqCst), 3);
        }

        /// M65: `fetch_many` routes a POST entry through
        /// `fetch_raw_with_method` (trait default) — the method
        /// and body reach the wire, and the response comes back.
        #[test]
        fn fetch_many_posts_via_fetch_request() {
            let server = EchoServer::start();
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let mut req = FetchRequest::new("default", server.url("/echo"));
            req.method = "POST".to_string();
            req.body = Some(b"ping".to_vec());
            let results = client.fetch_many(std::slice::from_ref(&req));
            assert_eq!(results.len(), 1);
            let resp = results.into_iter().next().unwrap().unwrap();
            assert_eq!(resp.status, 200);
            assert_eq!(resp.body, b"ping");
            let seen = server.log.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(seen.len(), 1);
            assert_eq!(seen[0].0, "POST");
            assert_eq!(seen[0].3, b"ping");
        }

        /// M65: a body over the 32 MB cap (M220) is refused before any
        /// network traffic (the server sees zero hits).
        #[test]
        fn oversize_body_is_refused_before_network() {
            let server = EchoServer::start();
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let big = vec![0u8; 32 * 1024 * 1024 + 1];
            let err = client
                .fetch_raw_with_method("default", &server.url("/echo"), "POST", &[], Some(&big), None)
                .unwrap_err();
            assert!(
                matches!(err, NetError::BodyTooLarge { limit } if limit == 32 * 1024 * 1024),
                "err: {err:?}"
            );
            assert_eq!(server.hits.load(Ordering::SeqCst), 0);
        }

        /// M140: a loopback server that echoes the received
        /// `Cookie` header (or `"(none)"`), plants `m44=1` on
        /// `/set`, and 302-redirects to a peer server on
        /// `/redirect-to-other`. Two servers on different ports
        /// share the host `127.0.0.1`, so the jar holds ONE
        /// cookie for both — only the credentials mode decides
        /// what the wire sees.
        struct CookieServer {
            port: u16,
            peer_port: Arc<std::sync::Mutex<Option<u16>>>,
        }

        impl CookieServer {
            fn start() -> CookieServer {
                use std::io::{Read, Write};
                use std::net::TcpListener;
                let peer_port: Arc<std::sync::Mutex<Option<u16>>> =
                    Arc::new(std::sync::Mutex::new(None));
                let listener = TcpListener::bind("127.0.0.1:0").expect("cookie server bind");
                let port = listener.local_addr().expect("cookie server addr").port();
                let peer_t = peer_port.clone();
                let self_port = port;
                std::thread::spawn(move || {
                    for stream in listener.incoming() {
                        let Ok(mut stream) = stream else { continue };
                        let _ = stream.set_nodelay(true);
                        let peer_c = peer_t.clone();
                        let self_p = self_port;
                        std::thread::spawn(move || {
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                            // M145: read one full HTTP request
                            // (headers + Content-Length body) per
                            // iteration, keeping leftover bytes
                            // buffered for the next request on this
                            // keep-alive connection. The old
                            // chunk-read treated a body arriving in
                            // its own segment as a new request.
                            let mut pending: Vec<u8> = Vec::new();
                            let mut chunk = [0u8; 4096];
                            loop {
                                // Find the header terminator in the
                                // buffered bytes, reading more until
                                // it (and the whole body) arrives.
                                let parsed = loop {
                                    if let Some(end) = pending
                                        .windows(4)
                                        .position(|w| w == b"\r\n\r\n")
                                    {
                                        let head = String::from_utf8_lossy(
                                            &pending[..end],
                                        )
                                        .into_owned();
                                        let mut hlines = head.lines();
                                        let first =
                                            hlines.next().unwrap_or("").to_string();
                                        let mut hdrs: Vec<(String, String)> =
                                            Vec::new();
                                        for l in hlines {
                                            if let Some((k, v)) = l.split_once(':') {
                                                hdrs.push((
                                                    k.trim().to_string(),
                                                    v.trim().to_string(),
                                                ));
                                            }
                                        }
                                        let content_length: usize = hdrs
                                            .iter()
                                            .find_map(|(k, v)| {
                                                if k.eq_ignore_ascii_case(
                                                    "content-length",
                                                ) {
                                                    v.parse().ok()
                                                } else {
                                                    None
                                                }
                                            })
                                            .unwrap_or(0);
                                        let body_start = end + 4;
                                        if pending.len() - body_start >= content_length
                                        {
                                            let req_body = pending[body_start
                                                ..body_start + content_length]
                                                .to_vec();
                                            pending.drain(..body_start + content_length);
                                            let mut parts =
                                                first.split_whitespace();
                                            let method = parts
                                                .next()
                                                .unwrap_or("GET")
                                                .to_string();
                                            let path = parts
                                                .next()
                                                .unwrap_or("/")
                                                .to_string();
                                            break Some((
                                                method, path, hdrs, req_body,
                                            ));
                                        }
                                    }
                                    match stream.read(&mut chunk) {
                                        Ok(0) | Err(_) => break None,
                                        Ok(n) => {
                                            pending.extend_from_slice(&chunk[..n])
                                        }
                                    }
                                };
                                let Some((method, path, headers, req_body)) = parsed
                                else {
                                    break;
                                };
                                let header = |name: &str| {
                                    headers
                                        .iter()
                                        .find(|(k, _)| k.eq_ignore_ascii_case(name))
                                        .map(|(_, v)| v.as_str())
                                };
                                let cookie = header("cookie").map(str::to_string);
                                let origin = header("origin").map(str::to_string);
                                        // M145: redirect helpers —
                                        // `to_peer` 302s/303s/307s/301s
                                        // to the peer's path (500 with
                                        // no peer set), `to_self` to
                                        // this server's path. Both
                                        // carry ACAO `*`: the CORS
                                        // check runs on redirect
                                        // responses too (M144 §5.6).
                                        let to_peer = |status: &'static str,
                                                       peer_path: &str|
                                         -> (&'static str, String, Vec<u8>) {
                                            let peer = *peer_c
                                                .lock()
                                                .unwrap_or_else(|e| e.into_inner());
                                            match peer {
                                                Some(p) => (
                                                    status,
                                                    format!(
                                                        "location: http://127.0.0.1:{p}{peer_path}\r\naccess-control-allow-origin: *\r\ncache-control: no-store\r\n"
                                                    ),
                                                    Vec::new(),
                                                ),
                                                None => (
                                                    "500 Internal Server Error",
                                                    "cache-control: no-store\r\n"
                                                        .to_string(),
                                                    b"no peer".to_vec(),
                                                ),
                                            }
                                        };
                                        let to_self = |status: &'static str,
                                                       self_path: &str|
                                         -> (&'static str, String, Vec<u8>) {
                                            (
                                                status,
                                                format!(
                                                    "location: http://127.0.0.1:{self_p}{self_path}\r\naccess-control-allow-origin: *\r\ncache-control: no-store\r\n"
                                                ),
                                                Vec::new(),
                                            )
                                        };
                                        let (status, extra, body): (&str, String, Vec<u8>) =
                                            if path == "/set" {
                                                (
                                                    "200 OK",
                                                    "set-cookie: m44=1; Path=/\r\ncache-control: no-store\r\n"
                                                        .to_string(),
                                                    b"set".to_vec(),
                                                )
                                            } else if path == "/echo" {
                                                (
                                                    "200 OK",
                                                    "cache-control: no-store\r\n".to_string(),
                                                    cookie
                                                        .clone()
                                                        .unwrap_or_else(|| "(none)".to_string())
                                                        .into_bytes(),
                                                )
                                            } else if path == "/echo-origin" {
                                                (
                                                    "200 OK",
                                                    "cache-control: no-store\r\n".to_string(),
                                                    origin
                                                        .clone()
                                                        .unwrap_or_else(|| "(none)".to_string())
                                                        .into_bytes(),
                                                )
                                            } else if path == "/redirect-chain" {
                                                // M144 item 2: first hop of a
                                                // redirect-BACK chain — 302 to the
                                                // peer's /redirect-back, which
                                                // 302s back to this server's
                                                // /echo-origin.
                                                let peer = *peer_c
                                                    .lock()
                                                    .unwrap_or_else(|e| e.into_inner());
                                                match peer {
                                                    Some(p) => (
                                                        "302 Found",
                                                        format!(
                                                            "location: http://127.0.0.1:{p}/redirect-back\r\ncache-control: no-store\r\n"
                                                        ),
                                                        Vec::new(),
                                                    ),
                                                    None => (
                                                        "500 Internal Server Error",
                                                        "cache-control: no-store\r\n".to_string(),
                                                        b"no peer".to_vec(),
                                                    ),
                                                }
                                            } else if path == "/redirect-back" {
                                                // M144 item 2: second hop — 302
                                                // BACK to the peer's /echo-origin.
                                                let peer = *peer_c
                                                    .lock()
                                                    .unwrap_or_else(|e| e.into_inner());
                                                match peer {
                                                    Some(p) => (
                                                        "302 Found",
                                                        format!(
                                                            "location: http://127.0.0.1:{p}/echo-origin\r\ncache-control: no-store\r\n"
                                                        ),
                                                        Vec::new(),
                                                    ),
                                                    None => (
                                                        "500 Internal Server Error",
                                                        "cache-control: no-store\r\n".to_string(),
                                                        b"no peer".to_vec(),
                                                    ),
                                                }
                                            } else if path == "/redirect-to-credentialed" {
                                                // M144 item 3: 302 to a URL with
                                                // embedded credentials on the
                                                // PEER origin (cross-origin target
                                                // — Fetch §4.5 step 9).
                                                let peer = *peer_c
                                                    .lock()
                                                    .unwrap_or_else(|e| e.into_inner());
                                                match peer {
                                                    Some(p) => (
                                                        "302 Found",
                                                        format!(
                                                            "location: http://user:pass@127.0.0.1:{p}/echo\r\ncache-control: no-store\r\n"
                                                        ),
                                                        Vec::new(),
                                                    ),
                                                    None => (
                                                        "500 Internal Server Error",
                                                        "cache-control: no-store\r\n".to_string(),
                                                        b"no peer".to_vec(),
                                                    ),
                                                }
                                            } else if path == "/redirect-to-credentialed-same" {
                                                // M144 item 3: 302 to a URL with
                                                // embedded credentials on THIS
                                                // origin (same-origin target —
                                                // Fetch §4.5 step 9 does NOT
                                                // block it on an untainted fetch).
                                                (
                                                    "302 Found",
                                                    format!(
                                                        "location: http://user:pass@127.0.0.1:{self_p}/echo\r\ncache-control: no-store\r\n"
                                                    ),
                                                    Vec::new(),
                                                )
                                            } else if path == "/redirect-to-other" {
                                                let peer = *peer_c
                                                    .lock()
                                                    .unwrap_or_else(|e| e.into_inner());
                                                match peer {
                                                    Some(p) => (
                                                        "302 Found",
                                                        format!(
                                                            "location: http://127.0.0.1:{p}/echo\r\ncache-control: no-store\r\n"
                                                        ),
                                                        Vec::new(),
                                                    ),
                                                    None => (
                                                        "500 Internal Server Error",
                                                        "cache-control: no-store\r\n".to_string(),
                                                        b"no peer".to_vec(),
                                                    ),
                                                }
                                            } else if path == "/echo-headers" {
                                                // M145: echo the request
                                                // the target actually saw —
                                                // method, body length +
                                                // body, and the headers
                                                // under test. The gate and
                                                // the engine tests parse
                                                // these `k=v` lines.
                                                let mut lines = vec![
                                                    format!("method={method}"),
                                                    format!("body-len={}", req_body.len()),
                                                    format!(
                                                        "body={}",
                                                        String::from_utf8_lossy(&req_body)
                                                    ),
                                                ];
                                                for name in [
                                                    "authorization",
                                                    "x-custom",
                                                    "accept",
                                                    "content-type",
                                                    "content-language",
                                                    "origin",
                                                ] {
                                                    lines.push(format!(
                                                        "{name}={}",
                                                        header(name).unwrap_or("(none)")
                                                    ));
                                                }
                                                (
                                                    "200 OK",
                                                    "access-control-allow-origin: *\r\ncache-control: no-store\r\n"
                                                        .to_string(),
                                                    lines.join("\n").into_bytes(),
                                                )
                                            } else if path == "/r302-other" {
                                                to_peer("302 Found", "/echo-headers")
                                            } else if path == "/r303-other" {
                                                to_peer("303 See Other", "/echo-headers")
                                            } else if path == "/r307-other" {
                                                to_peer(
                                                    "307 Temporary Redirect",
                                                    "/echo-headers",
                                                )
                                            } else if path == "/r301-other" {
                                                to_peer(
                                                    "301 Moved Permanently",
                                                    "/echo-headers",
                                                )
                                            } else if path == "/r302-same" {
                                                to_self("302 Found", "/echo-headers")
                                            } else if path == "/r302-to-redirect" {
                                                // M145 latch test: 302 to
                                                // the peer's /r302-same,
                                                // which 302s to the peer's
                                                // own /echo-headers — a
                                                // cross-origin hop followed
                                                // by a same-origin one.
                                                to_peer("302 Found", "/r302-same")
                                            } else {
                                                (
                                                    "200 OK",
                                                    "cache-control: no-store\r\n".to_string(),
                                                    b"ok".to_vec(),
                                                )
                                            };
                                        let resp = format!(
                                            "HTTP/1.1 {status}\r\n{extra}content-length: {}\r\nconnection: keep-alive\r\n\r\n",
                                            body.len()
                                        );
                                        let mut out = resp.into_bytes();
                                        out.extend_from_slice(&body);
                                if stream.write_all(&out).is_err() {
                                    break;
                                }
                                let _ = stream.flush();
                            }
                        });
                    }
                });
                CookieServer { port, peer_port }
            }

            fn url(&self, path: &str) -> String {
                format!("http://127.0.0.1:{}/{}", self.port, path.trim_start_matches('/'))
            }

            fn set_peer(&self, port: u16) {
                *self.peer_port.lock().unwrap_or_else(|e| e.into_inner()) = Some(port);
            }
        }

        /// M140: plant `m44=1` in a fresh client's jar via
        /// `/set`, then fetch `url` with the given credentials
        /// and return the echoed cookie (or `"(none)"`).
        fn fetch_echo_with_credentials(
            client: &mut HyperClient,
            plant_url: &str,
            url: &str,
            credentials: Option<FetchCredentials>,
        ) -> String {
            client.fetch("default", plant_url).unwrap();
            let resp = client
                .fetch_raw_with_method("default", url, "GET", &[], None, credentials)
                .unwrap();
            String::from_utf8_lossy(&resp.body).into_owned()
        }

        #[test]
        fn cookies_allowed_omit_never() {
            use crate::redirect::parse_http_url;
            let hop = parse_http_url("http://example.com/echo").unwrap();
            let origin = parse_http_url("http://example.com/page").unwrap();
            assert!(!cookies_allowed(&CredentialsMode::Omit, &hop, Some(&origin), false));
            let x = parse_http_url("http://other.com/echo").unwrap();
            assert!(!cookies_allowed(&CredentialsMode::Omit, &x, Some(&origin), false));
            assert!(!cookies_allowed(&CredentialsMode::Omit, &hop, Some(&origin), true));
            assert!(!cookies_allowed(&CredentialsMode::Omit, &hop, None, false));
        }

        #[test]
        fn cookies_allowed_include_always() {
            use crate::redirect::parse_http_url;
            let hop = parse_http_url("http://other.com/echo").unwrap();
            let origin = parse_http_url("http://example.com/page").unwrap();
            assert!(cookies_allowed(&CredentialsMode::Include, &hop, Some(&origin), false));
            assert!(cookies_allowed(&CredentialsMode::Include, &hop, Some(&origin), true));
            assert!(cookies_allowed(&CredentialsMode::Include, &hop, None, false));
        }

        #[test]
        fn cookies_allowed_same_origin_matches() {
            use crate::redirect::parse_http_url;
            let hop = parse_http_url("http://example.com/echo").unwrap();
            let origin = parse_http_url("http://example.com/page").unwrap();
            assert!(cookies_allowed(&CredentialsMode::SameOrigin, &hop, Some(&origin), false));
        }

        #[test]
        fn cookies_allowed_same_origin_cross_origin_drops() {
            use crate::redirect::parse_http_url;
            let hop = parse_http_url("http://other.com/echo").unwrap();
            let origin = parse_http_url("http://example.com/page").unwrap();
            assert!(!cookies_allowed(&CredentialsMode::SameOrigin, &hop, Some(&origin), false));
            // A tainted fetch drops even on a same-origin hop.
            let same = parse_http_url("http://example.com/echo").unwrap();
            assert!(!cookies_allowed(&CredentialsMode::SameOrigin, &same, Some(&origin), true));
        }

        #[test]
        fn cookies_allowed_default_port_equivalence() {
            use crate::redirect::parse_http_url;
            // `http://host` == `http://host:80` (effective port).
            let hop = parse_http_url("http://example.com/echo").unwrap();
            let origin = parse_http_url("http://example.com:80/page").unwrap();
            assert!(cookies_allowed(&CredentialsMode::SameOrigin, &hop, Some(&origin), false));
            let hop80 = parse_http_url("http://example.com:80/echo").unwrap();
            let origin_bare = parse_http_url("http://example.com/page").unwrap();
            assert!(cookies_allowed(
                &CredentialsMode::SameOrigin,
                &hop80,
                Some(&origin_bare),
                false
            ));
            // A different explicit port is cross-origin.
            let hop8080 = parse_http_url("http://example.com:8080/echo").unwrap();
            assert!(!cookies_allowed(
                &CredentialsMode::SameOrigin,
                &hop8080,
                Some(&origin_bare),
                false
            ));
        }

        #[test]
        fn fetch_credentials_omit_suppresses_cross_origin() {
            let a = CookieServer::start();
            let b = CookieServer::start();
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let got = fetch_echo_with_credentials(
                &mut client,
                &a.url("/set"),
                &b.url("/echo"),
                Some(FetchCredentials {
                    mode: CredentialsMode::Omit,
                    origin: a.url("/page"),
                }),
            );
            assert_eq!(got, "(none)");
        }

        #[test]
        fn fetch_credentials_omit_suppresses_same_origin() {
            let a = CookieServer::start();
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let got = fetch_echo_with_credentials(
                &mut client,
                &a.url("/set"),
                &a.url("/echo"),
                Some(FetchCredentials {
                    mode: CredentialsMode::Omit,
                    origin: a.url("/page"),
                }),
            );
            assert_eq!(got, "(none)");
        }

        #[test]
        fn fetch_credentials_default_drops_cross_origin() {
            let a = CookieServer::start();
            let b = CookieServer::start();
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let got = fetch_echo_with_credentials(
                &mut client,
                &a.url("/set"),
                &b.url("/echo"),
                Some(FetchCredentials {
                    mode: CredentialsMode::SameOrigin,
                    origin: a.url("/page"),
                }),
            );
            assert_eq!(got, "(none)");
        }

        #[test]
        fn fetch_credentials_include_sends_cross_origin() {
            let a = CookieServer::start();
            let b = CookieServer::start();
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let got = fetch_echo_with_credentials(
                &mut client,
                &a.url("/set"),
                &b.url("/echo"),
                Some(FetchCredentials {
                    mode: CredentialsMode::Include,
                    origin: a.url("/page"),
                }),
            );
            assert_eq!(got, "m44=1");
        }

        #[test]
        fn fetch_credentials_redirect_drops_on_cross_origin_hop() {
            let a = CookieServer::start();
            let b = CookieServer::start();
            a.set_peer(b.port);
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let got = fetch_echo_with_credentials(
                &mut client,
                &a.url("/set"),
                &a.url("/redirect-to-other"),
                Some(FetchCredentials {
                    mode: CredentialsMode::SameOrigin,
                    origin: a.url("/page"),
                }),
            );
            assert_eq!(got, "(none)");
        }

        #[test]
        fn fetch_credentials_redirect_stays_dropped() {
            // Live spec §2.4 flip: a default-mode fetch that
            // starts cross-origin and redirects BACK to the
            // request origin does NOT re-attach cookies — the
            // response tainting stays "cors" for the chain.
            let a = CookieServer::start();
            let b = CookieServer::start();
            b.set_peer(a.port);
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let got = fetch_echo_with_credentials(
                &mut client,
                &a.url("/set"),
                &b.url("/redirect-to-other"),
                Some(FetchCredentials {
                    mode: CredentialsMode::SameOrigin,
                    origin: a.url("/page"),
                }),
            );
            assert_eq!(got, "(none)");
        }

        /// M144 item 2: the redirect-BACK hop carries `Origin`.
        /// Chain: A /redirect-chain -> B /redirect-back -> A
        /// /echo-origin. The final hop is same-origin with the
        /// request origin, but the fetch is already tainted
        /// `cors` (Fetch §3.2 step 3 + §4.1 step 12 — the live
        /// spec appends the serialized request origin on EVERY
        /// hop once tainted; there is no `Origin: null` rule).
        /// On the old tree the final hop sends no `Origin`
        /// and the echo reads "(none)".
        #[test]
        fn fetch_origin_sent_on_redirect_back_hop() {
            let a = CookieServer::start();
            let b = CookieServer::start();
            a.set_peer(b.port);
            b.set_peer(a.port);
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let resp = client
                .fetch_raw_with_method(
                    "default",
                    &a.url("/redirect-chain"),
                    "GET",
                    &[],
                    None,
                    Some(FetchCredentials {
                        mode: CredentialsMode::Include,
                        origin: a.url("/page"),
                    }),
                )
                .unwrap();
            assert_eq!(resp.status, 200);
            assert_eq!(
                String::from_utf8_lossy(&resp.body),
                format!("http://127.0.0.1:{}", a.port)
            );
        }

        /// M144 item 2 control: a same-origin-only fetch sends
        /// no `Origin` (untainted, GET — spec-correct per §3.2;
        /// the untainted non-GET/HEAD case is the M138 §5.3
        /// follow-up, still open).
        #[test]
        fn fetch_origin_absent_on_same_origin_only_chain() {
            let a = CookieServer::start();
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let resp = client
                .fetch_raw_with_method(
                    "default",
                    &a.url("/echo-origin"),
                    "GET",
                    &[],
                    None,
                    Some(FetchCredentials {
                        mode: CredentialsMode::Include,
                        origin: a.url("/page"),
                    }),
                )
                .unwrap();
            assert_eq!(resp.status, 200);
            assert_eq!(String::from_utf8_lossy(&resp.body), "(none)");
        }

        /// M144 item 3: Fetch §4.5 step 9 — a `cors`-mode fetch
        /// must not follow a redirect to a URL with embedded
        /// credentials when the target is cross-origin with the
        /// request origin. The error is a network error
        /// (`CredentialedRedirect`), which the JS layer surfaces
        /// as a `TypeError`.
        #[test]
        fn fetch_credentialed_redirect_cross_origin_target_is_blocked() {
            let a = CookieServer::start();
            let b = CookieServer::start();
            a.set_peer(b.port);
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let err = client
                .fetch_raw_with_method(
                    "default",
                    &a.url("/redirect-to-credentialed"),
                    "GET",
                    &[],
                    None,
                    Some(FetchCredentials {
                        mode: CredentialsMode::Include,
                        origin: a.url("/page"),
                    }),
                )
                .unwrap_err();
            match err {
                NetError::CredentialedRedirect { location } => {
                    assert!(location.contains("user:pass@"), "{location}");
                }
                other => panic!("expected CredentialedRedirect, got {other}"),
            }
        }

        /// M144 item 3 control: the block is `cors`-mode only —
        /// a channel-less request (navigation / subresource,
        /// `credentials: None`) follows the credentialed
        /// redirect (userinfo stripped on resolve) and resolves.
        #[test]
        fn fetch_credentialed_redirect_without_channel_follows() {
            let a = CookieServer::start();
            let b = CookieServer::start();
            a.set_peer(b.port);
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let resp = client
                .fetch_raw_with_method(
                    "default",
                    &a.url("/redirect-to-credentialed"),
                    "GET",
                    &[],
                    None,
                    None,
                )
                .unwrap();
            assert_eq!(resp.status, 200);
        }

        /// M144 item 3 control: Fetch §4.5 step 9 does NOT block
        /// a credentialed redirect whose target IS same-origin
        /// with the request origin on an untainted fetch (step 10
        /// needs tainting `cors`, which a same-origin-only chain
        /// never acquires).
        #[test]
        fn fetch_credentialed_redirect_same_origin_target_follows() {
            let a = CookieServer::start();
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let resp = client
                .fetch_raw_with_method(
                    "default",
                    &a.url("/redirect-to-credentialed-same"),
                    "GET",
                    &[],
                    None,
                    Some(FetchCredentials {
                        mode: CredentialsMode::Include,
                        origin: a.url("/page"),
                    }),
                )
                .unwrap();
            assert_eq!(resp.status, 200);
        }

        /// M145: parse the /echo-headers `k=v` lines into a map.
        fn echo_headers(body: &[u8]) -> HashMap<String, String> {
            String::from_utf8_lossy(body)
                .lines()
                .filter_map(|l| {
                    let (k, v) = l.split_once('=')?;
                    Some((k.to_string(), v.to_string()))
                })
                .collect()
        }

        /// M145: fetch `url` with the given method, headers and
        /// body, and return the /echo-headers observation at the
        /// end of the redirect chain.
        fn fetch_echo_headers(
            client: &mut HyperClient,
            url: &str,
            method: &str,
            headers: &[(String, String)],
            body: Option<&[u8]>,
            credentials: Option<FetchCredentials>,
        ) -> HashMap<String, String> {
            let resp = client
                .fetch_raw_with_method("default", url, method, headers, body, credentials)
                .unwrap();
            assert_eq!(resp.status, 200);
            echo_headers(&resp.body)
        }

        fn m145_credentials(origin: &str) -> Option<FetchCredentials> {
            Some(FetchCredentials {
                mode: CredentialsMode::Include,
                origin: origin.to_string(),
            })
        }

        /// M145 step 13 repro: `Authorization` + `X-Custom` are
        /// stripped on a cross-origin redirect hop; the
        /// safelisted `Accept` survives. FAILS on the old tree
        /// (the leak: `Authorization` present at the target).
        #[test]
        fn fetch_auth_stripped_on_cross_origin_redirect() {
            let a = CookieServer::start();
            let b = CookieServer::start();
            a.set_peer(b.port);
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let got = fetch_echo_headers(
                &mut client,
                &a.url("/r302-other"),
                "GET",
                &[
                    ("authorization".to_string(), "Bearer x".to_string()),
                    ("x-custom".to_string(), "1".to_string()),
                    ("accept".to_string(), "text/html".to_string()),
                ],
                None,
                m145_credentials(&a.url("/page")),
            );
            assert_eq!(got.get("authorization").map(String::as_str), Some("(none)"));
            assert_eq!(got.get("x-custom").map(String::as_str), Some("(none)"));
            assert_eq!(got.get("accept").map(String::as_str), Some("text/html"));
        }

        /// M145 step 13 control: a same-origin redirect hop
        /// strips nothing — `Authorization` arrives intact.
        /// Passes on the old tree too.
        #[test]
        fn fetch_auth_kept_on_same_origin_redirect() {
            let a = CookieServer::start();
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let got = fetch_echo_headers(
                &mut client,
                &a.url("/r302-same"),
                "GET",
                &[("authorization".to_string(), "Bearer x".to_string())],
                None,
                m145_credentials(&a.url("/page")),
            );
            assert_eq!(got.get("authorization").map(String::as_str), Some("Bearer x"));
        }

        /// M145 step 13, gate (g) trap in engine form: the fetch
        /// starts cross-origin (tainted from hop 1 — the request
        /// origin is A, the first URL is B) but the redirect hop
        /// itself is same-origin (B -> B), so step 13 does NOT
        /// strip and `Authorization` survives. Passes on the old
        /// tree (no strip at all) AND the fixed tree; it FAILS
        /// only on a `tainted`-based implementation. That is the
        /// point: it pins the per-hop-pair trigger, not the
        /// old-tree behaviour.
        #[test]
        fn fetch_auth_kept_when_redirect_hop_is_same_origin() {
            let a = CookieServer::start();
            let b = CookieServer::start();
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let got = fetch_echo_headers(
                &mut client,
                &b.url("/r302-same"),
                "GET",
                &[("authorization".to_string(), "Bearer x".to_string())],
                None,
                m145_credentials(&a.url("/page")),
            );
            assert_eq!(got.get("authorization").map(String::as_str), Some("Bearer x"));
        }

        /// M145 step 13 latch: once stripped on a cross-origin
        /// hop, the headers never come back, even when a later
        /// hop returns to a same-origin target (A -> B -> B).
        /// FAILS on the old tree (`Authorization` present at
        /// the end).
        #[test]
        fn fetch_auth_stays_stripped_after_redirect_back() {
            let a = CookieServer::start();
            let b = CookieServer::start();
            a.set_peer(b.port);
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let got = fetch_echo_headers(
                &mut client,
                &a.url("/r302-to-redirect"),
                "GET",
                &[("authorization".to_string(), "Bearer x".to_string())],
                None,
                m145_credentials(&a.url("/page")),
            );
            assert_eq!(got.get("authorization").map(String::as_str), Some("(none)"));
        }

        /// M145 step 12 repro: POST + 303 cross-origin converts
        /// to GET with a null body and drops `Content-Type`
        /// (and `Authorization` via step 13). FAILS on the old
        /// tree (POST + body + `Content-Type` resent).
        #[test]
        fn fetch_post_303_cross_origin_converts_to_get() {
            let a = CookieServer::start();
            let b = CookieServer::start();
            a.set_peer(b.port);
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let got = fetch_echo_headers(
                &mut client,
                &a.url("/r303-other"),
                "POST",
                &[
                    (
                        "content-type".to_string(),
                        "application/x-www-form-urlencoded".to_string(),
                    ),
                    ("authorization".to_string(), "Bearer x".to_string()),
                ],
                Some(b"hello=1"),
                m145_credentials(&a.url("/page")),
            );
            assert_eq!(got.get("method").map(String::as_str), Some("GET"));
            assert_eq!(got.get("body-len").map(String::as_str), Some("0"));
            assert_eq!(got.get("body").map(String::as_str), Some(""));
            assert_eq!(got.get("content-type").map(String::as_str), Some("(none)"));
            assert_eq!(got.get("authorization").map(String::as_str), Some("(none)"));
        }

        /// M145 step 12, same-origin: POST + 302 converts to GET
        /// too — step 12 is NOT a cross-origin rule. FAILS on
        /// the old tree.
        #[test]
        fn fetch_post_302_same_origin_converts_to_get() {
            let a = CookieServer::start();
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let got = fetch_echo_headers(
                &mut client,
                &a.url("/r302-same"),
                "POST",
                &[(
                    "content-type".to_string(),
                    "application/x-www-form-urlencoded".to_string(),
                )],
                Some(b"hello=1"),
                m145_credentials(&a.url("/page")),
            );
            assert_eq!(got.get("method").map(String::as_str), Some("GET"));
            assert_eq!(got.get("body-len").map(String::as_str), Some("0"));
            assert_eq!(got.get("content-type").map(String::as_str), Some("(none)"));
        }

        /// M145 step 12 negative: POST + 307 cross-origin keeps
        /// POST + body + `Content-Type`; only step 13 strips
        /// `Authorization`. The method/body half PASSES on the
        /// old tree; the `Authorization` half FAILS there.
        #[test]
        fn fetch_post_307_cross_origin_keeps_post() {
            let a = CookieServer::start();
            let b = CookieServer::start();
            a.set_peer(b.port);
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let got = fetch_echo_headers(
                &mut client,
                &a.url("/r307-other"),
                "POST",
                &[
                    (
                        "content-type".to_string(),
                        "application/x-www-form-urlencoded".to_string(),
                    ),
                    ("authorization".to_string(), "Bearer x".to_string()),
                ],
                Some(b"hello=1"),
                m145_credentials(&a.url("/page")),
            );
            assert_eq!(got.get("method").map(String::as_str), Some("POST"));
            assert_eq!(got.get("body-len").map(String::as_str), Some("7"));
            assert_eq!(got.get("body").map(String::as_str), Some("hello=1"));
            assert_eq!(
                got.get("content-type").map(String::as_str),
                Some("application/x-www-form-urlencoded")
            );
            assert_eq!(got.get("authorization").map(String::as_str), Some("(none)"));
        }

        /// M145 step 12: POST + 301 cross-origin converts to GET
        /// (301 + POST is the first bullet of step 12).
        #[test]
        fn fetch_post_301_cross_origin_converts_to_get() {
            let a = CookieServer::start();
            let b = CookieServer::start();
            a.set_peer(b.port);
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let got = fetch_echo_headers(
                &mut client,
                &a.url("/r301-other"),
                "POST",
                &[(
                    "content-type".to_string(),
                    "application/x-www-form-urlencoded".to_string(),
                )],
                Some(b"hello=1"),
                m145_credentials(&a.url("/page")),
            );
            assert_eq!(got.get("method").map(String::as_str), Some("GET"));
            assert_eq!(got.get("body-len").map(String::as_str), Some("0"));
            assert_eq!(got.get("content-type").map(String::as_str), Some("(none)"));
        }

        /// M145 step 12: PUT + 303 cross-origin converts to GET
        /// (303 + "method is not GET or HEAD").
        #[test]
        fn fetch_put_303_cross_origin_converts_to_get() {
            let a = CookieServer::start();
            let b = CookieServer::start();
            a.set_peer(b.port);
            let mut client = HyperClient::new(NetConfig::default()).unwrap();
            let got = fetch_echo_headers(
                &mut client,
                &a.url("/r303-other"),
                "PUT",
                &[(
                    "content-type".to_string(),
                    "application/x-www-form-urlencoded".to_string(),
                )],
                Some(b"hello=1"),
                m145_credentials(&a.url("/page")),
            );
            assert_eq!(got.get("method").map(String::as_str), Some("GET"));
            assert_eq!(got.get("body-len").map(String::as_str), Some("0"));
            assert_eq!(got.get("content-type").map(String::as_str), Some("(none)"));
        }

        /// M145 step 13, name-only predicate: the four
        /// CORS-safelisted names survive regardless of value;
        /// everything else goes — including `Range` (privileged,
        /// §2.2.2) and `Origin` / `Cookie` (engine headers,
        /// never author headers, but not safelisted names).
        #[test]
        fn cors_safelisted_header_names() {
            assert!(is_cors_safelisted_header_name("Accept"));
            assert!(is_cors_safelisted_header_name("accept-language"));
            assert!(is_cors_safelisted_header_name("CONTENT-LANGUAGE"));
            assert!(is_cors_safelisted_header_name("Content-Type"));
            assert!(!is_cors_safelisted_header_name("Authorization"));
            assert!(!is_cors_safelisted_header_name("X-Custom"));
            assert!(!is_cors_safelisted_header_name("Range"));
            assert!(!is_cors_safelisted_header_name("Origin"));
            assert!(!is_cors_safelisted_header_name("Cookie"));
        }

        /// M145 step 12, name-only predicate: the four
        /// request-body-header names; `Content-Length` is NOT
        /// one of them (hyper derives it from the body).
        #[test]
        fn request_body_header_names() {
            assert!(is_request_body_header_name("Content-Encoding"));
            assert!(is_request_body_header_name("Content-Language"));
            assert!(is_request_body_header_name("Content-Location"));
            assert!(is_request_body_header_name("Content-Type"));
            assert!(!is_request_body_header_name("Content-Length"));
            assert!(!is_request_body_header_name("Accept"));
            assert!(!is_request_body_header_name("Authorization"));
        }
    }
}
