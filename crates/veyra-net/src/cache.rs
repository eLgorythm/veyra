//! In-memory HTTP cache (GET only, no persistence in M6).
//!
//! Rules:
//! - `Cache-Control: no-store` → never stored.
//! - `Cache-Control: no-cache` → stored, but never fresh: every fetch
//!   revalidates.
//! - `max-age=N` / `Expires` → freshness window from `stored_at`.
//! - Only status 200 responses are cached.
//! - Revalidation sends `If-None-Match` (ETag) / `If-Modified-Since`;
//!   a 304 answer serves the stored body with updated headers.
//! - Eviction is oldest-first when either the entry cap or the byte
//!   cap is exceeded.
//! - M220 A200-M1: `Vary` selecting headers are part of the key
//!   (a mismatched variant is a miss, never a wrong hit);
//!   `Vary: *` / `Vary: Cookie` / `Vary: Authorization` responses
//!   are never stored, and a response to an authorized request
//!   is stored only when RFC 9111 §3.5 allows it (`public`,
//!   `s-maxage`, or `must-revalidate`) and served only to the
//!   same Authorization value.

use std::time::{Duration, Instant, SystemTime};

use crate::cookies::parse_http_date;

#[derive(Debug, Clone)]
pub struct CachedResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub stored_at: Instant,
    pub max_age: Option<Duration>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// The HTTP version of the response that produced this
    /// entry (`"http/1.1"` / `"http/2"`) — a cache hit replays
    /// it, so a hit's `protocol` is the real one (M59).
    pub version: String,
}

impl CachedResponse {
    /// Fresh when a max-age is set and the window has not passed.
    /// Entries without any freshness information are stale.
    pub fn is_fresh(&self, now: Instant) -> bool {
        match self.max_age {
            Some(age) => now.duration_since(self.stored_at) < age,
            None => false,
        }
    }

    /// Freshness lifetime in seconds (for tests/diagnostics).
    pub fn freshness_lifetime(&self) -> Option<Duration> {
        self.max_age
    }
}

#[derive(Debug)]
struct Entry {
    url: String,
    response: CachedResponse,
    /// True when `no-cache` was present: stored but never fresh.
    no_cache: bool,
    /// M220: `Vary` selecting header names + the request values
    /// they had when this variant was stored.
    vary: Vec<(String, Option<String>)>,
    /// M220: the Authorization value of the storing request.
    authorization: Option<String>,
}

impl Entry {
    fn matches(&self, request_headers: &[(String, String)]) -> bool {
        if self.authorization != header(request_headers, "authorization") {
            return false;
        }
        self.vary.iter().all(|(name, stored)| {
            &header(request_headers, name) == stored
        })
    }
}

#[derive(Debug, Default)]
pub struct MemoryCache {
    entries: Vec<Entry>,
    max_entries: usize,
    max_bytes: usize,
    bytes: usize,
}

impl MemoryCache {
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        MemoryCache {
            entries: Vec::new(),
            max_entries,
            max_bytes,
            bytes: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Look up a fresh entry. Stale entries return `None` (the caller
    /// revalidates via [`MemoryCache::revalidate_headers`]).
    pub fn get(
        &mut self,
        url: &str,
        request_headers: &[(String, String)],
    ) -> Option<CachedResponse> {
        let now = Instant::now();
        let pos = self
            .entries
            .iter()
            .position(|e| e.url == url && e.matches(request_headers))?;
        let entry = &self.entries[pos];
        if entry.no_cache || !entry.response.is_fresh(now) {
            return None;
        }
        // Fresh hit: move to the back (eviction is oldest-first).
        let entry = self.entries.remove(pos);
        let response = entry.response.clone();
        self.entries.push(entry);
        Some(response)
    }

    /// The stored entry for `url` regardless of freshness (used by the
    /// client to build revalidation headers and to serve 304s).
    pub fn get_stale(
        &self,
        url: &str,
        request_headers: &[(String, String)],
    ) -> Option<CachedResponse> {
        self.entries
            .iter()
            .find(|e| e.url == url && e.matches(request_headers))
            .map(|e| e.response.clone())
    }

    /// Revalidation headers for `url` (`If-None-Match` / `If-Modified-Since`).
    pub fn revalidate_headers(
        &self,
        url: &str,
        request_headers: &[(String, String)],
    ) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if let Some(entry) = self
            .entries
            .iter()
            .find(|e| e.url == url && e.matches(request_headers))
        {
            if let Some(etag) = &entry.response.etag {
                out.push(("If-None-Match".to_string(), etag.clone()));
            }
            if let Some(lm) = &entry.response.last_modified {
                out.push(("If-Modified-Since".to_string(), lm.clone()));
            }
        }
        out
    }

    /// Store a response. Honours `no-store` (never stored) and only
    /// caches status 200. Evicts oldest-first while over either cap.
    pub fn put(
        &mut self,
        url: String,
        resp: CachedResponse,
        request_headers: &[(String, String)],
    ) {
        if resp.status != 200 {
            return;
        }
        let cc = cache_control(&resp.headers);
        if cc.no_store {
            return;
        }
        // M220 A200-M1: Vary handling. `*`, Cookie and
        // Authorization variants are never stored (their
        // selecting values are not stable request headers we
        // can key on honestly); other fields become key parts.
        let mut vary: Vec<(String, Option<String>)> = Vec::new();
        for value in resp
            .headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("vary"))
            .map(|(_, v)| v.as_str())
        {
            for field in value.split(',') {
                let field = field.trim().to_ascii_lowercase();
                if field.is_empty() {
                    continue;
                }
                if matches!(field.as_str(), "*" | "cookie" | "authorization") {
                    return;
                }
                if !vary.iter().any(|(n, _)| *n == field) {
                    let selected = header(request_headers, &field);
                    vary.push((field, selected));
                }
            }
        }
        // RFC 9111 §3.5: authorized responses need an explicit
        // shared-cache allowance to be stored at all.
        let authorization = header(request_headers, "authorization");
        if authorization.is_some() && !(cc.public || cc.s_maxage || cc.must_revalidate) {
            return;
        }
        // A response bigger than the whole cache can never be stored.
        if resp.body.len() > self.max_bytes {
            return;
        }
        self.entries.retain(|e| e.url != url);
        self.bytes = self
            .entries
            .iter()
            .map(|e| e.response.body.len())
            .sum::<usize>();
        self.bytes += resp.body.len();
        self.entries.push(Entry {
            url,
            response: resp,
            no_cache: cc.no_cache,
            vary,
            authorization,
        });
        while self.entries.len() > self.max_entries || self.bytes > self.max_bytes {
            let Some(oldest) = self.entries.first() else {
                break;
            };
            self.bytes -= oldest.response.body.len();
            self.entries.remove(0);
        }
    }

    /// Replace the headers of a stored entry (used after a 304: the
    /// body stays, headers + freshness are refreshed).
    pub fn update_headers(&mut self, url: &str, headers: Vec<(String, String)>) {
        // M220: a 304 that introduces `Vary: *` invalidates the
        // stored variant instead of refreshing it.
        if headers.iter().any(|(k, v)| {
            k.eq_ignore_ascii_case("vary")
                && v.split(',').any(|f| f.trim() == "*")
        }) {
            self.entries.retain(|e| e.url != url);
            self.bytes = self
                .entries
                .iter()
                .map(|e| e.response.body.len())
                .sum::<usize>();
            return;
        }
        let Some(entry) = self.entries.iter_mut().find(|e| e.url == url) else {
            return;
        };
        let cc = cache_control(&headers);
        entry.response.headers = headers;
        entry.response.max_age = freshness(&entry.response.headers, entry.response.stored_at);
        entry.response.etag = header(&entry.response.headers, "etag");
        entry.response.last_modified = header(&entry.response.headers, "last-modified");
        entry.no_cache = cc.no_cache;
        entry.response.stored_at = Instant::now();
    }

    /// Remove all entries.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }
}

#[derive(Debug, Default)]
pub(crate) struct CacheControl {
    pub no_store: bool,
    pub no_cache: bool,
    pub max_age: Option<Duration>,
    pub public: bool,
    pub s_maxage: bool,
    pub must_revalidate: bool,
}

pub(crate) fn cache_control(headers: &[(String, String)]) -> CacheControl {
    let mut cc = CacheControl::default();
    for value in headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("cache-control"))
        .map(|(_, v)| v.as_str())
    {
        for directive in value.split(',') {
            let d = directive.trim().to_ascii_lowercase();
            match d.as_str() {
                "no-store" => cc.no_store = true,
                "no-cache" => cc.no_cache = true,
                "public" => cc.public = true,
                "must-revalidate" => cc.must_revalidate = true,
                _ if d.starts_with("s-maxage=") => cc.s_maxage = true,
                _ => {
                    if let Some(n) = d.strip_prefix("max-age=") {
                        if let Ok(secs) = n.trim().parse::<u64>() {
                            cc.max_age = Some(Duration::from_secs(secs));
                        }
                    }
                }
            }
        }
    }
    cc
}

/// Case-insensitive header lookup.
pub(crate) fn header(headers: &[(String, String)], name: &str) -> Option<String> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.clone())
}

/// Freshness lifetime from `max-age` or `Expires`.
pub(crate) fn freshness(headers: &[(String, String)], _stored_at: Instant) -> Option<Duration> {
    let cc = cache_control(headers);
    if let Some(age) = cc.max_age {
        return Some(age);
    }
    let expires = header(headers, "expires")?;
    let expiry = parse_http_date(&expires)?;
    match expiry.duration_since(SystemTime::now()) {
        // In the future: fresh for the remaining window.
        Ok(d) => Some(d),
        // In the past: already stale, but keep a zero lifetime so the
        // entry is stored for revalidation.
        Err(_) => Some(Duration::from_secs(0)),
    }
}

/// Build a `CachedResponse` from a fetched response's parts.
pub fn build_cached(
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    version: String,
) -> CachedResponse {
    let stored_at = Instant::now();
    CachedResponse {
        status,
        headers: headers.clone(),
        body,
        stored_at,
        max_age: freshness(&headers, stored_at),
        etag: header(&headers, "etag"),
        last_modified: header(&headers, "last-modified"),
        version,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn cached(status: u16, hdrs: &[(&str, &str)], body: &[u8]) -> CachedResponse {
        build_cached(
            status,
            headers(hdrs),
            body.to_vec(),
            "http/1.1".to_string(),
        )
    }

    #[test]
    fn fresh_hit_and_expiry() {
        let mut cache = MemoryCache::new(100, 1024 * 1024);
        cache.put(
            "https://example.com/a".to_string(),
            cached(200, &[("Cache-Control", "max-age=60")], b"hello"),
            &[],
        );
        assert_eq!(cache.len(), 1);
        let hit = cache.get("https://example.com/a", &[]).unwrap();
        assert_eq!(hit.body, b"hello");
        // No freshness information: stored but never fresh.
        cache.put(
            "https://example.com/b".to_string(),
            cached(200, &[], b"stale"),
            &[],
        );
        assert!(cache.get("https://example.com/b", &[]).is_none());
        assert!(cache.get_stale("https://example.com/b", &[]).is_some());
    }

    #[test]
    fn no_store_never_cached_and_no_cache_revalidates() {
        let mut cache = MemoryCache::new(100, 1024 * 1024);
        cache.put(
            "https://example.com/ns".to_string(),
            cached(200, &[("Cache-Control", "no-store")], b"x"),
            &[],
        );
        assert_eq!(cache.len(), 0);
        cache.put(
            "https://example.com/nc".to_string(),
            cached(200, &[("Cache-Control", "no-cache, max-age=60")], b"y"),
            &[],
        );
        assert_eq!(cache.len(), 1);
        // Stored, but no-cache means never a fresh hit.
        assert!(cache.get("https://example.com/nc", &[]).is_none());
        // Only non-200 responses are never cached.
        cache.put(
            "https://example.com/404".to_string(),
            cached(404, &[("Cache-Control", "max-age=60")], b"n"),
            &[],
        );
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn eviction_oldest_first() {
        let mut cache = MemoryCache::new(2, 10);
        cache.put(
            "https://example.com/1".to_string(),
            cached(200, &[("Cache-Control", "max-age=60")], b"1234"),
            &[],
        );
        cache.put(
            "https://example.com/2".to_string(),
            cached(200, &[("Cache-Control", "max-age=60")], b"5678"),
            &[],
        );
        assert_eq!(cache.len(), 2);
        // Third entry exceeds the entry cap: the oldest goes.
        cache.put(
            "https://example.com/3".to_string(),
            cached(200, &[("Cache-Control", "max-age=60")], b"90"),
            &[],
        );
        assert_eq!(cache.len(), 2);
        assert!(cache.get_stale("https://example.com/1", &[]).is_none());
        assert!(cache.get_stale("https://example.com/3", &[]).is_some());
        // A body bigger than the whole byte cap is never stored.
        cache.put(
            "https://example.com/big".to_string(),
            cached(200, &[("Cache-Control", "max-age=60")], b"0123456789ABCDEF"),
            &[],
        );
        assert!(cache.get_stale("https://example.com/big", &[]).is_none());
    }

    #[test]
    fn revalidation_headers_and_304_update() {
        let mut cache = MemoryCache::new(100, 1024 * 1024);
        cache.put(
            "https://example.com/e".to_string(),
            cached(
                200,
                &[
                    ("Cache-Control", "max-age=0"),
                    ("ETag", "\"v1\""),
                    ("Last-Modified", "Wed, 21 Oct 2015 07:28:00 GMT"),
                ],
                b"body-v1",
            ),
            &[],
        );
        let hdrs = cache.revalidate_headers("https://example.com/e", &[]);
        assert!(hdrs.iter().any(|(k, v)| k == "If-None-Match" && v == "\"v1\""));
        assert!(hdrs.iter().any(|(k, _)| k == "If-Modified-Since"));
        // 304 refreshes headers and freshness; the body is kept.
        cache.update_headers(
            "https://example.com/e",
            headers(&[("Cache-Control", "max-age=60"), ("ETag", "\"v2\"")]),
        );
        let entry = cache.get("https://example.com/e", &[]).unwrap();
        assert_eq!(entry.body, b"body-v1");
        assert_eq!(entry.etag.as_deref(), Some("\"v2\""));
    }
    #[test]
    fn vary_and_authorization_key_the_entry() {
        // M220 A200-M1.
        let mut cache = MemoryCache::new(100, 1024 * 1024);
        let en = headers(&[("Accept-Language", "en")]);
        let id = headers(&[("Accept-Language", "id")]);
        cache.put(
            "https://example.com/v".to_string(),
            cached(
                200,
                &[("Cache-Control", "max-age=60"), ("Vary", "Accept-Language")],
                b"english",
            ),
            &en,
        );
        assert_eq!(cache.get("https://example.com/v", &en).unwrap().body, b"english");
        // A different variant is a miss, never the wrong body.
        assert!(cache.get("https://example.com/v", &id).is_none());
        assert!(cache.get("https://example.com/v", &[]).is_none());
        // Vary: * is never stored.
        cache.put(
            "https://example.com/star".to_string(),
            cached(200, &[("Cache-Control", "max-age=60"), ("Vary", "*")], b"x"),
            &[],
        );
        assert!(cache.get_stale("https://example.com/star", &[]).is_none());
        // Authorized response without public/s-maxage/
        // must-revalidate is never stored.
        let auth = headers(&[("Authorization", "Bearer a")]);
        cache.put(
            "https://example.com/me".to_string(),
            cached(200, &[("Cache-Control", "max-age=60")], b"secret"),
            &auth,
        );
        assert!(cache.get_stale("https://example.com/me", &auth).is_none());
        // With `public` it stores, but only serves the same
        // Authorization value.
        cache.put(
            "https://example.com/pub".to_string(),
            cached(200, &[("Cache-Control", "public, max-age=60")], b"shared"),
            &auth,
        );
        assert!(cache.get("https://example.com/pub", &auth).is_some());
        let other = headers(&[("Authorization", "Bearer b")]);
        assert!(cache.get("https://example.com/pub", &other).is_none());
        assert!(cache.get("https://example.com/pub", &[]).is_none());
    }
}
