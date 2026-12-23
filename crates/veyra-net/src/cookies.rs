//! In-memory cookie jar (no persistence in M6).
//!
//! - Parses `name=value` plus `Domain`/`Path`/`Expires`/`Max-Age`/
//!   `Secure`/`HttpOnly`/`SameSite`; malformed attributes are ignored,
//!   never panicking.
//! - Matching: domain-suffix (host == domain or ends with
//!   `.domain`), path-prefix, `Secure` only on `https`, expired
//!   cookies are dropped lazily.
//! - `SameSite` enforced since M201 (H5): Strict/Lax/None,
//!   default Lax, None requires Secure; see `header_for_ctx`.
//! - M42: `list()` / `set()` / `remove()` let the engine and the
//!   protocol servers enumerate and insert cookies by explicit
//!   fields (CDP `Storage.*`, BiDi `storage.*`). `HttpOnly` is
//!   parsed and reported (it was ignored before M42).

use std::time::{Duration, SystemTime};

use veyra_core::VeyraUrl;

#[derive(Debug, Clone)]
struct Cookie {
    name: String,
    value: String,
    /// None = host-only cookie (only the exact request host).
    domain: Option<String>,
    host_only: bool,
    path: String,
    expires: Option<SystemTime>,
    secure: bool,
    http_only: bool,
    same_site: Option<String>,
}

/// One stored cookie, as enumerated by `CookieJar::list()` (M42).
/// All fields are cloned out of the jar; `expires` is `None` for
/// a session cookie. `domain` is stored WITHOUT a leading dot
/// (parse strips it); the CDP/BiDi serializers add the dot back
/// for domain cookies (the Chrome convention).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookieView {
    pub name: String,
    pub value: String,
    pub domain: Option<String>,
    pub host_only: bool,
    pub path: String,
    pub expires: Option<SystemTime>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: Option<String>,
}

/// One cookie to insert by explicit fields (M42): the shape CDP
/// `Storage.setCookies` / BiDi `storage.setCookie` produce after
/// validation. `domain` is stored without a leading dot;
/// `host_only` distinguishes a host-only cookie (from a `url`)
/// from a domain cookie (from a `domain` field). `expires` in
/// the past DELETES the cookie of the same name/domain/path
/// instead of storing it (the `expires: 0` delete the Playwright
/// driver uses for filtered `clearCookies`).
#[derive(Debug, Clone)]
pub struct CookieInput {
    pub name: String,
    pub value: String,
    pub domain: Option<String>,
    pub host_only: bool,
    pub path: String,
    pub expires: Option<SystemTime>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: Option<String>,
}

impl From<&Cookie> for CookieView {
    fn from(c: &Cookie) -> Self {
        CookieView {
            name: c.name.clone(),
            value: c.value.clone(),
            domain: c.domain.clone(),
            host_only: c.host_only,
            path: c.path.clone(),
            expires: c.expires,
            secure: c.secure,
            http_only: c.http_only,
            same_site: c.same_site.clone(),
        }
    }
}

impl Cookie {
    fn is_expired(&self, now: SystemTime) -> bool {
        match self.expires {
            Some(t) => t <= now,
            None => false,
        }
    }

    fn matches(&self, url: &VeyraUrl, now: SystemTime) -> bool {
        if self.is_expired(now) {
            return false;
        }
        if self.secure && url.scheme != "https" {
            // Potentially trustworthy loopback hosts receive
            // Secure cookies over http (Chrome parity; M233
            // document.cookie on http://127.0.0.1).
            let host = url.host.to_ascii_lowercase();
            let trustworthy = host == "localhost"
                || host.ends_with(".localhost")
                || host.starts_with("127.")
                || host == "::1"
                || host == "[::1]";
            if !trustworthy {
                return false;
            }
        }
        let host = url.host.to_ascii_lowercase();
        if self.host_only {
            // Host-only: only the exact request host.
            if let Some(domain) = &self.domain {
                if host != *domain {
                    return false;
                }
            }
        } else if let Some(domain) = &self.domain {
            // Domain cookie: exact host or a subdomain boundary.
            if host != *domain && !host.ends_with(&format!(".{domain}")) {
                return false;
            }
        }
        // M220 (Low bundle): RFC 6265 §5.1.4 path-match — equal,
        // or cookie-path is a prefix ending in '/', or prefix
        // whose next request-path char is '/'. `/foo` must not
        // match `/foobar`.
        let path_match = url.path == self.path
            || (url.path.starts_with(&self.path)
                && (self.path.ends_with('/')
                    || url.path.as_bytes().get(self.path.len()) == Some(&b'/')));
        if !path_match {
            return false;
        }
        true
    }
}

/// Maximum live cookies per jar — one jar per browser context
/// (M47 Phase 3). Measured: Wikipedia sets 12 cookies in the
/// default context. 1024 is ~85x that — generous for a long
/// session across many sites — and bounds a jar to ~0.3–0.4 MB
/// (a cookie is a few hundred bytes at most). Chrome caps 180
/// per domain; 1024 total across all domains is the same order
/// as a handful of heavy domains. Eviction is oldest-first,
/// like `MemoryCache`.
pub const MAX_COOKIES_PER_JAR: usize = 1024;

#[derive(Debug, Default)]
pub struct CookieJar {
    cookies: Vec<Cookie>,
}

impl CookieJar {
    pub fn new() -> Self {
        CookieJar::default()
    }

    pub fn clear(&mut self) {
        self.cookies.clear();
    }

    /// Number of non-expired cookies stored.
    pub fn count(&self) -> usize {
        let now = SystemTime::now();
        self.cookies.iter().filter(|c| !c.is_expired(now)).count()
    }

    /// Evict oldest-first down to the cap. Both `set()` and
    /// `store()` purge expired cookies before pushing, so at
    /// this point every entry is live.
    fn enforce_cap(&mut self) {
        while self.cookies.len() > MAX_COOKIES_PER_JAR {
            self.cookies.remove(0);
        }
    }

    /// All non-expired cookies, as views (M42). Used by CDP
    /// `Storage.getCookies` / BiDi `storage.getCookies` — the
    /// driver filters client-side, so the jar returns everything
    /// in the context. Expired cookies are filtered, not purged
    /// (this takes `&self`).
    pub fn list(&self) -> Vec<CookieView> {
        let now = SystemTime::now();
        self.cookies
            .iter()
            .filter(|c| !c.is_expired(now))
            .map(CookieView::from)
            .collect()
    }

    /// Insert one cookie by explicit fields (M42). Same
    /// replacement rule as `store()`: a cookie with the same
    /// name/domain/path is replaced; an `expires` in the past
    /// DELETES the cookie of the same name/domain/path instead
    /// of storing it (the `expires: 0` delete).
    pub fn set(&mut self, input: CookieInput) {
        // M201 H5: SameSite=None requires Secure, also via
        // the protocol insert path.
        if input.same_site.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("none"))
            && !input.secure
        {
            return;
        }
        let cookie = Cookie {
            name: input.name,
            value: input.value,
            domain: input.domain,
            host_only: input.host_only,
            path: input.path,
            expires: input.expires,
            secure: input.secure,
            http_only: input.http_only,
            same_site: input.same_site,
        };
        if cookie.is_expired(SystemTime::now()) {
            self.cookies.retain(|c| {
                !(c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path)
            });
            return;
        }
        self.purge_expired();
        self.cookies.retain(|c| {
            !(c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path)
        });
        self.cookies.push(cookie);
        self.enforce_cap();
    }

    /// Remove cookies matching ALL given filters (M42): a `None`
    /// filter is a wildcard. A `domain` filter matches the
    /// stored domain (leading dots are stripped first, so
    /// `".example.com"` and `"example.com"` match the same
    /// cookie). Used by BiDi `storage.deleteCookies`.
    pub fn remove(
        &mut self,
        name: Option<&str>,
        domain: Option<&str>,
        path: Option<&str>,
    ) {
        let domain = domain.map(|d| d.trim_start_matches('.').to_ascii_lowercase());
        self.cookies.retain(|c| {
            if let Some(n) = name {
                if c.name != n {
                    return true;
                }
            }
            if let Some(d) = &domain {
                if c.domain.as_deref() != Some(d.as_str()) {
                    return true;
                }
            }
            if let Some(p) = path {
                if c.path != p {
                    return true;
                }
            }
            false
        });
    }

    fn purge_expired(&mut self) {
        let now = SystemTime::now();
        self.cookies.retain(|c| !c.is_expired(now));
    }

    /// Store one `Set-Cookie` header value received for `request_url`.
    pub fn store(&mut self, set_cookie: &str, request_url: &VeyraUrl) {
        let Some(cookie) = parse_set_cookie(set_cookie, request_url) else {
            return;
        };
        self.store_parsed(cookie);
    }

    /// M233: `document.cookie` setter — same cookie-string
    /// parsing as `Set-Cookie`, except an `HttpOnly`
    /// attribute is ignored (script cannot create an
    /// HttpOnly cookie).
    pub fn store_document(&mut self, cookie_string: &str, request_url: &VeyraUrl) {
        let Some(mut cookie) = parse_set_cookie(cookie_string, request_url) else {
            return;
        };
        cookie.http_only = false;
        self.store_parsed(cookie);
    }

    /// M233: `document.cookie` getter — the non-HttpOnly
    /// cookies matching `url`, `name=value` joined with
    /// `"; "`, empty string when none. Attributes are
    /// never included.
    pub fn document_cookie(&self, url: &VeyraUrl) -> String {
        let now = SystemTime::now();
        self.cookies
            .iter()
            .filter(|c| !c.http_only && c.matches(url, now))
            .map(|c| format!("{}={}", c.name, c.value))
            .collect::<Vec<_>>()
            .join("; ")
    }

    fn store_parsed(&mut self, cookie: Cookie) {
        // Expired on arrival: remove any existing cookie of the same
        // name/domain/path instead of storing it.
        if cookie.is_expired(SystemTime::now()) {
            self.cookies.retain(|c| {
                !(c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path)
            });
            return;
        }
        self.purge_expired();
        // Replace a cookie with the same name/domain/path.
        self.cookies.retain(|c| {
            !(c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path)
        });
        self.cookies.push(cookie);
        self.enforce_cap();
    }

    /// The `Cookie` request header for `url`, or `None` when no cookie
    /// matches. Cookies are joined in stored order.
    pub fn header_for(&self, url: &VeyraUrl) -> Option<String> {
        let now = SystemTime::now();
        let parts: Vec<String> = self
            .cookies
            .iter()
            .filter(|c| c.matches(url, now))
            .map(|c| format!("{}={}", c.name, c.value))
            .collect();
        if parts.is_empty() {
            None
        } else {
            Some(parts.join("; "))
        }
    }

    /// M201 H5: `header_for` with SameSite enforcement.
    /// `site_for_cookies` is the host of the top-level context
    /// (or the initiator for a top-level navigation); `None`
    /// (user/CDP navigation) sends everything. Cross-site:
    /// Strict never, Lax only on a top-level navigation with
    /// a safe method, None always (Secure already required at
    /// store time). Absent SameSite defaults to Lax.
    pub fn header_for_ctx(
        &self,
        url: &VeyraUrl,
        site_for_cookies: Option<&str>,
        top_navigation: bool,
        method: &str,
    ) -> Option<String> {
        let now = SystemTime::now();
        let safe = matches!(method.to_ascii_uppercase().as_str(), "GET" | "HEAD" | "OPTIONS" | "TRACE");
        let parts: Vec<String> = self
            .cookies
            .iter()
            .filter(|c| c.matches(url, now))
            .filter(|c| {
                let Some(site_host) = site_for_cookies else { return true };
                let cookie_host = c.domain.as_deref().unwrap_or(&url.host);
                if crate::client::site_of_host(site_host)
                    == crate::client::site_of_host(cookie_host)
                {
                    return true;
                }
                match c.same_site.as_deref() {
                    Some("None") => true,
                    Some("Strict") => false,
                    // Lax + default.
                    _ => top_navigation && safe,
                }
            })
            .map(|c| format!("{}={}", c.name, c.value))
            .collect();
        if parts.is_empty() { None } else { Some(parts.join("; ")) }
    }
}

/// Parse one `Set-Cookie` value. Returns `None` for a malformed
/// name/value pair (no `=`, empty name).
fn parse_set_cookie(set_cookie: &str, request_url: &VeyraUrl) -> Option<Cookie> {
    let mut parts = set_cookie.split(';');
    let first = parts.next()?.trim();
    let (name, value) = first.split_once('=')?;
    let name = name.trim();
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    let value = value.trim().to_string();
    let mut cookie = Cookie {
        name: name.to_string(),
        value,
        domain: Some(request_url.host.to_ascii_lowercase()),
        host_only: true,
        path: default_cookie_path(&request_url.path),
        expires: None,
        secure: false,
        http_only: false,
        same_site: None,
    };
    let mut max_age: Option<Duration> = None;
    for attr in parts {
        let attr = attr.trim();
        if attr.is_empty() {
            continue;
        }
        let (key, val) = match attr.split_once('=') {
            Some((k, v)) => (k.trim().to_ascii_lowercase(), Some(v.trim())),
            None => (attr.to_ascii_lowercase(), None),
        };
        match (key.as_str(), val) {
            ("domain", Some(v)) => {
                let d = v.trim_start_matches('.').to_ascii_lowercase();
                if !d.is_empty() {
                    cookie.domain = Some(d);
                    cookie.host_only = false;
                }
            }
            ("path", Some(v)) => {
                if v.starts_with('/') {
                    cookie.path = v.to_string();
                }
            }
            ("expires", Some(v)) => {
                cookie.expires = parse_http_date(v);
            }
            ("max-age", Some(v)) => {
                if let Ok(secs) = v.parse::<i64>() {
                    if secs >= 0 {
                        max_age = Some(Duration::from_secs(secs as u64));
                    } else {
                        // Negative Max-Age expires the cookie immediately.
                        cookie.expires = Some(SystemTime::UNIX_EPOCH);
                    }
                }
            }
            ("secure", _) => cookie.secure = true,
            ("httponly", _) => cookie.http_only = true,
            ("samesite", Some(v)) => {
                // M201 H5: normalize; unknown values are
                // ignored (treated as absent = default Lax).
                cookie.same_site = match v.to_ascii_lowercase().as_str() {
                    "strict" => Some("Strict".to_string()),
                    "lax" => Some("Lax".to_string()),
                    "none" => Some("None".to_string()),
                    _ => None,
                };
            }
            _ => {} // Unknown attributes are ignored.
        }
    }
    // Max-Age takes precedence over Expires (RFC 6265 §5.3).
    if let Some(age) = max_age {
        cookie.expires = SystemTime::now().checked_add(age);
    }
    // M200 A200-C1/H5: validate Domain + prefixes (RFC 6265bis).
    let host = request_url.host.to_ascii_lowercase();
    let secure_origin = request_url.scheme == "https"
        || host == "localhost" || host.ends_with(".localhost")
        || host.starts_with("127.") || host == "::1" || host == "[::1]";
    if cookie.secure && !secure_origin {
        return None;
    }
    // M201 H5: SameSite=None requires Secure (RFC 6265bis).
    if cookie.same_site.as_deref() == Some("None") && !cookie.secure {
        return None;
    }
    if !cookie.host_only {
        let d = cookie.domain.as_deref().unwrap_or("");
        let suffix_ok = host == d || host.ends_with(&format!(".{d}"));
        if !suffix_ok || is_public_suffix(d) {
            return None;
        }
    }
    let lname = cookie.name.to_ascii_lowercase();
    if lname.starts_with("__secure-") && !cookie.secure {
        return None;
    }
    if lname.starts_with("__host-")
        && (!cookie.secure || !cookie.host_only || cookie.path != "/")
    {
        return None;
    }
    Some(cookie)
}


/// M200/M202: public-suffix guard for cookie `Domain` —
/// the shared list in `client::PUBLIC_SUFFIXES` (expanded
/// M202; still not the full PSL — a missing suffix degrades
/// to allowing that Domain, the documented residual).
fn is_public_suffix(domain: &str) -> bool {
    crate::client::is_public_suffix(domain)
}

/// Default cookie path: the request path up to (and including) the
/// last '/', or "/" when there is none. Also used by the protocol
/// servers for `Storage.setCookies` cookies given by `url` (the
/// driver's `rewriteCookies` rule).
pub fn default_cookie_path(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(i) => path[..=i].to_string(),
    }
}

/// Parse an IMF-fixdate (`Wed, 21 Oct 2015 07:28:00 GMT`). Returns
/// `None` for anything unparseable. Also used by the cache for
/// `Expires` headers.
pub(crate) fn parse_http_date(s: &str) -> Option<SystemTime> {
    let s = s.trim();
    // "Wed, 21 Oct 2015 07:28:00 GMT"
    let s = s.strip_suffix(" GMT").or_else(|| s.strip_suffix(" UTC"))?;
    let mut it = s.split_whitespace();
    let _weekday = it.next()?; // "Wed,"
    let day: u32 = it.next()?.parse().ok()?;
    let month = match it.next()? {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let year: i64 = it.next()?.parse().ok()?;
    let time = it.next()?;
    let mut t = time.split(':');
    let hour: i64 = t.next()?.parse().ok()?;
    let min: i64 = t.next()?.parse().ok()?;
    let sec: i64 = t.next()?.parse().ok()?;
    // M220 (Low bundle): reject impossible dates instead of
    // rolling them over (Feb 31, negative years/hours, extra
    // trailing tokens).
    if it.next().is_some() || t.next().is_some() {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        _ => 28,
    };
    if !(1601..=9999).contains(&year)
        || !(1..=days_in_month).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&min)
        || !(0..=60).contains(&sec)
    {
        return None;
    }
    // Days since epoch (civil-from-days algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp as i64 + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let secs = days * 86_400 + hour * 3600 + min * 60 + sec;
    if secs <= 0 {
        // A past Expires (the delete-cookie idiom) is the epoch,
        // not a parse failure.
        return Some(SystemTime::UNIX_EPOCH);
    }
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(secs as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_core::parse_url;

    fn url(s: &str) -> VeyraUrl {
        parse_url(s).unwrap()
    }

    #[test]
    fn basic_store_and_match() {
        let mut jar = CookieJar::new();
        let req = url("https://example.com/a/b");
        jar.store("session=abc123; Path=/a; Secure", &req);
        assert_eq!(jar.count(), 1);
        assert_eq!(
            jar.header_for(&url("https://example.com/a/b")).as_deref(),
            Some("session=abc123")
        );
        // Secure cookies are not sent over http.
        assert_eq!(jar.header_for(&url("http://example.com/a/b")), None);
        // Path prefix: /a matches, /other does not.
        assert_eq!(jar.header_for(&url("https://example.com/other")), None);
        // Domain suffix: subdomains match a Domain cookie.
        let mut jar2 = CookieJar::new();
        jar2.store("d=1; Domain=example.com; Path=/", &req);
        assert_eq!(
            jar2.header_for(&url("https://sub.example.com/")).as_deref(),
            Some("d=1")
        );
        // ...but not a suffix that is not a subdomain boundary.
        assert_eq!(jar2.header_for(&url("https://badexample.com/")), None);
        // Host-only cookies do not leak to subdomains.
        let mut jar3 = CookieJar::new();
        jar3.store("h=1; Path=/", &req);
        assert_eq!(jar3.header_for(&url("https://sub.example.com/")), None);
    }

    #[test]
    fn expiry_and_malformed_are_handled() {
        let mut jar = CookieJar::new();
        let req = url("https://example.com/");
        // Already-expired cookie is never stored.
        jar.store("old=1; Expires=Wed, 21 Oct 2015 07:28:00 GMT", &req);
        assert_eq!(jar.count(), 0);
        // Negative Max-Age expires immediately.
        jar.store("gone=1; Max-Age=-5", &req);
        assert_eq!(jar.count(), 0);
        // Malformed values are ignored, never panicking.
        jar.store("noequals", &req);
        jar.store("=noname", &req);
        jar.store("", &req);
        jar.store("ok=1; Domain=; Path=nope; Max-Age=banana", &req);
        assert_eq!(jar.count(), 1);
        assert_eq!(
            jar.header_for(&url("https://example.com/")).as_deref(),
            Some("ok=1")
        );
        // Setting an expired value removes the live cookie.
        jar.store("ok=2; Expires=Wed, 21 Oct 2015 07:28:00 GMT", &req);
        assert_eq!(jar.count(), 0);
    }

    #[test]
    fn http_date_parsing() {
        let t = parse_http_date("Wed, 21 Oct 2015 07:28:00 GMT").unwrap();
        assert_eq!(
            t.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs(),
            1_445_412_480
        );
        assert_eq!(parse_http_date("not a date"), None);
        assert_eq!(parse_http_date("Wed, 32 Oct 2015 07:28:00 GMT"), None);
    }

    // M42: list / set / remove by explicit fields.

    fn input(
        name: &str,
        value: &str,
        domain: Option<&str>,
        host_only: bool,
    ) -> CookieInput {
        CookieInput {
            name: name.to_string(),
            value: value.to_string(),
            domain: domain.map(str::to_string),
            host_only,
            path: "/".to_string(),
            expires: None,
            secure: false,
            http_only: false,
            same_site: None,
        }
    }

    #[test]
    fn list_reports_all_fields_including_http_only() {
        let mut jar = CookieJar::new();
        let req = url("https://example.com/a/b");
        // HttpOnly used to be ignored at parse (pre-M42); it must
        // now survive into the enumerated view.
        jar.store(
            "s=1; Path=/; HttpOnly; Secure; SameSite=Strict",
            &req,
        );
        jar.store("d=2; Domain=example.com; Path=/; Max-Age=3600", &req);
        let listed = jar.list();
        assert_eq!(listed.len(), 2);
        let s = listed.iter().find(|c| c.name == "s").unwrap();
        assert_eq!(s.value, "1");
        assert_eq!(s.domain.as_deref(), Some("example.com"));
        assert!(s.host_only);
        assert_eq!(s.path, "/");
        assert!(s.expires.is_none());
        assert!(s.secure);
        assert!(s.http_only);
        assert_eq!(s.same_site.as_deref(), Some("Strict"));
        let d = listed.iter().find(|c| c.name == "d").unwrap();
        assert!(!d.host_only);
        assert!(d.expires.is_some());
        assert!(!d.http_only);
        // Expired cookies are not listed.
        jar.store("old=1; Expires=Wed, 21 Oct 2015 07:28:00 GMT", &req);
        assert_eq!(jar.list().len(), 2);
    }

    #[test]
    fn set_replaces_and_expired_set_deletes() {
        let mut jar = CookieJar::new();
        jar.set(input("a", "1", Some("example.com"), false));
        jar.set(input("a", "2", Some("example.com"), false));
        assert_eq!(jar.count(), 1);
        assert_eq!(jar.list()[0].value, "2");
        // Same name, different domain: a different cookie.
        jar.set(input("a", "3", Some("other.com"), false));
        assert_eq!(jar.count(), 2);
        // Expired-on-arrival deletes the same name/domain/path.
        let mut gone = input("a", "", Some("example.com"), false);
        gone.expires = Some(SystemTime::UNIX_EPOCH);
        jar.set(gone);
        assert_eq!(jar.count(), 1);
        assert_eq!(jar.list()[0].domain.as_deref(), Some("other.com"));
    }

    #[test]
    fn remove_filters_by_name_domain_path() {
        let mut jar = CookieJar::new();
        jar.set(input("a", "1", Some("example.com"), false));
        jar.set(input("b", "2", Some("example.com"), false));
        let mut c = input("a", "3", Some("other.com"), false);
        c.path = "/x".to_string();
        jar.set(c);
        // Name only.
        jar.remove(Some("b"), None, None);
        assert_eq!(jar.count(), 2);
        // Domain filter (leading dot tolerated).
        jar.remove(None, Some(".example.com"), None);
        assert_eq!(jar.count(), 1);
        assert_eq!(jar.list()[0].domain.as_deref(), Some("other.com"));
        // Path filter.
        jar.remove(None, None, Some("/other"));
        assert_eq!(jar.count(), 1);
        jar.remove(None, None, Some("/x"));
        assert_eq!(jar.count(), 0);
    }

    #[test]
    fn default_cookie_path_cases() {
        assert_eq!(default_cookie_path("/"), "/");
        assert_eq!(default_cookie_path("/a/b"), "/a/");
        assert_eq!(default_cookie_path("/a/b/"), "/a/b/");
        assert_eq!(default_cookie_path(""), "/");
    }

    /// M47 Phase 3: the jar caps at `MAX_COOKIES_PER_JAR`,
    /// oldest-first, on both insert paths (`store` and `set`).
    #[test]
    fn jar_caps_at_max_cookies_oldest_first() {
        let req = url("https://example.com/");
        let mut jar = CookieJar::new();
        for i in 0..MAX_COOKIES_PER_JAR + 1 {
            jar.store(&format!("c{i}=v{i}; Path=/"), &req);
        }
        assert_eq!(jar.count(), MAX_COOKIES_PER_JAR);
        let listed = jar.list();
        let names: Vec<&str> = listed.iter().map(|c| c.name.as_str()).collect();
        assert!(!names.contains(&"c0"));
        assert!(names.contains(&format!("c{MAX_COOKIES_PER_JAR}").as_str()));
        // Replacing an existing cookie does not grow the jar.
        jar.store("c1=new; Path=/", &req);
        assert_eq!(jar.count(), MAX_COOKIES_PER_JAR);

        let mut jar2 = CookieJar::new();
        for i in 0..MAX_COOKIES_PER_JAR + 1 {
            jar2.set(input(&format!("s{i}"), "v", Some("example.com"), false));
        }
        assert_eq!(jar2.count(), MAX_COOKIES_PER_JAR);
        assert!(jar2.list().iter().all(|c| c.name != "s0"));
        assert!(jar2.list().iter().any(|c| c.name == format!("s{MAX_COOKIES_PER_JAR}")));
    }

    #[test]
    fn m200_domain_and_prefix_validation() {
        let mut jar = CookieJar::new();
        let evil = url("https://evil.com/");
        jar.store("a=1; Domain=victim.com; Path=/", &evil);
        jar.store("b=1; Domain=com; Path=/", &evil);
        jar.store("c=1; Domain=co.uk; Path=/", &url("https://x.co.uk/"));
        assert_eq!(jar.count(), 0);
        jar.store("d=1; Domain=example.com; Path=/", &url("https://sub.example.com/"));
        assert_eq!(jar.count(), 1);
        // Secure from http rejected; __Host- rules.
        jar.store("e=1; Secure; Path=/", &url("http://example.com/"));
        jar.store("__Host-f=1; Path=/", &url("https://example.com/"));
        jar.store("__Host-g=1; Secure; Path=/; Domain=example.com", &url("https://example.com/"));
        assert_eq!(jar.count(), 1);
        jar.store("__Host-h=1; Secure; Path=/", &url("https://example.com/"));
        assert_eq!(jar.count(), 2);
    }
}
