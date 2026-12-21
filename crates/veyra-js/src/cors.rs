//! CORS Tier 1 (M138) + Tier 3 (M151) — Fetch Standard §2.2
//! (safelist), §4.8 (preflight), §4.9 (preflight cache),
//! §4.10 (CORS check), for `fetch()` and XHR. Module loader
//! CORS is Tier 2 (M142). M151 adds the `no-cors` / opaque
//! arm, the `request-no-cors` guard, the shared preflight
//! orchestration (`maybe_preflight`, used by both callers),
//! and the corrected safelist value checks (the M138 helper
//! missed the §2.2.2 punctuation bytes, the
//! `Content-Language` byte set, and the 128-byte value cap).
//!
//! All CORS logic lives here: pure functions plus one cache
//! type. `bindings.rs` only calls into this module — no CORS
//! logic is scattered in the binding. Nothing here touches the
//! network or Boa: the binding supplies the request data and the
//! hook's response headers, and this module answers
//! allow/deny + what to send. The one exception is the
//! `Content-Type` essence, which reuses `HttpResponse::
//! content_type_essence` from `veyra-net` — the exact parser
//! the MIME gate already uses (M138 §1.1), not a second parser.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// A CORS-safelisted method (Fetch Standard §2.2.1): GET, HEAD,
/// POST only. Compared case-insensitively — the binding already
/// uppercases the method, but the predicate does not rely on it.
pub fn is_cors_safelisted_method(method: &str) -> bool {
    method.eq_ignore_ascii_case("get")
        || method.eq_ignore_ascii_case("head")
        || method.eq_ignore_ascii_case("post")
}

/// A CORS-unsafe request-header byte (Fetch Standard §2.2.2):
/// a control byte other than HTAB (0x09), DEL (0x7F), or one
/// of the thirteen punctuation bytes `" ( ) : < > ? @ [ \ ] { }`.
/// Non-ASCII bytes (>= 0x80, obs-text) are NOT unsafe.
/// M151: the M138 version checked control bytes + DEL only —
/// the live text lists the punctuation too (the 2026-11-26
/// research note §2.6 had it right; the helper was the gap).
pub fn contains_cors_unsafe_request_header_byte(value: &str) -> bool {
    value.bytes().any(|b| {
        b <= 0x08
            || (0x0a..=0x1f).contains(&b)
            || b == 0x7f
            || matches!(
                b,
                b'"' | b'('
                    | b')'
                    | b':'
                    | b'<'
                    | b'>'
                    | b'?'
                    | b'@'
                    | b'['
                    | b'\\'
                    | b']'
                    | b'{'
                    | b'}'
            )
    })
}

/// `Range` is safelisted ONLY as `bytes=<start>-<end>` with both
/// bounds present (Fetch Standard §2.2.2) — never the suffix
/// form `bytes=-500`, never an open-ended `bytes=500-`.
fn is_safelisted_range_value(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("bytes=") else {
        return false;
    };
    let Some((start, end)) = rest.split_once('-') else {
        return false;
    };
    !start.is_empty()
        && !end.is_empty()
        && start.bytes().all(|b| b.is_ascii_digit())
        && end.bytes().all(|b| b.is_ascii_digit())
}

/// The byte set a `Content-Language` (and `Accept-Language`)
/// value may contain (Fetch Standard §2.2.2): digits, upper-
/// and lower-case ASCII letters, SP, `*`, `,`, `-`, `.`, `;`,
/// `=`.
fn is_cors_safelisted_language_value(value: &str) -> bool {
    value.bytes().all(|b| {
        b.is_ascii_alphanumeric() || matches!(b, b' ' | b'*' | b',' | b'-' | b'.' | b';' | b'=')
    })
}

/// A CORS-safelisted request-header (Fetch Standard §2.2.2):
/// `Accept`, `Accept-Language`, `Content-Language`,
/// `Content-Type` (with the value rules below), `Range` (only
/// the `bytes=start-end` form). Any other name is unsafe.
/// `Content-Type` is safelisted only when its value has no
/// CORS-unsafe byte AND its essence parses to
/// `application/x-www-form-urlencoded`, `multipart/form-data`,
/// or `text/plain` — the essence comes from
/// `HttpResponse::content_type_essence`, the MIME gate's parser.
/// M151 corrections (live text §2.2.2 — the M138 version had
/// three gaps): (a) step 1 — a value longer than 128 bytes is
/// never safelisted; (b) `Accept` / `Content-Type` values must
/// have no CORS-unsafe byte (M138 checked the `Content-Type`
/// essence only); (c) `Accept-Language` and `Content-Language`
/// share the byte-set check above — the two names fall under
/// ONE case in the live text, so the 2026-11-26 research note
/// §2.6 grouping (`Accept-Language` with `Accept`, unsafe-byte
/// check) was wrong and the live text wins.
pub fn is_cors_safelisted_header(name: &str, value: &str) -> bool {
    if value.len() > 128 {
        return false;
    }
    if name.eq_ignore_ascii_case("content-type") {
        if contains_cors_unsafe_request_header_byte(value) {
            return false;
        }
        let essence = veyra_net::HttpResponse::content_type_essence(value);
        return essence == "application/x-www-form-urlencoded"
            || essence == "multipart/form-data"
            || essence == "text/plain";
    }
    if name.eq_ignore_ascii_case("range") {
        return is_safelisted_range_value(value);
    }
    if name.eq_ignore_ascii_case("accept") {
        return !contains_cors_unsafe_request_header_byte(value);
    }
    if name.eq_ignore_ascii_case("accept-language")
        || name.eq_ignore_ascii_case("content-language")
    {
        return is_cors_safelisted_language_value(value);
    }
    false
}

/// Do these request headers force a preflight? True when any
/// header is CORS-unsafe, OR when the total of the safelisted
/// header VALUES exceeds 1024 bytes (Fetch Standard §2.2.2 —
/// then everything is unsafe). The caller passes the FINAL
/// headers (forbidden headers stripped, default `Content-Type`
/// applied) — the decision is made on what will actually be
/// sent.
pub fn request_headers_need_preflight(headers: &[(String, String)]) -> bool {
    let mut safelisted_total: usize = 0;
    for (name, value) in headers {
        if is_cors_safelisted_header(name, value) {
            safelisted_total += value.len();
        } else {
            return true;
        }
    }
    safelisted_total > 1024
}

/// The CORS-unsafe header names of a request: names that are not
/// safelisted (with their values). Returned lowercased, in
/// request order, deduplicated — this is what the preflight's
/// `Access-Control-Request-Headers` carries and what the cache
/// key stores.
pub fn cors_unsafe_header_names(headers: &[(String, String)]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (name, value) in headers {
        if !is_cors_safelisted_header(name, value) {
            let lower = name.to_ascii_lowercase();
            if !names.contains(&lower) {
                names.push(lower);
            }
        }
    }
    names
}

/// A forbidden request-header name (Fetch Standard §2.2.2): the
/// full spec list, not a guess. JS-set headers with these names
/// are REMOVED silently (spec behavior — the header is dropped,
/// not an error). `Proxy-*` and `Sec-*` match by prefix,
/// case-insensitively.
pub fn is_forbidden_header_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("proxy-") || lower.starts_with("sec-") {
        return true;
    }
    matches!(
        lower.as_str(),
        "accept-charset"
            | "accept-encoding"
            | "access-control-request-headers"
            | "access-control-request-method"
            | "connection"
            | "content-length"
            | "cookie"
            | "cookie2"
            | "date"
            | "dnt"
            | "expect"
            | "host"
            | "keep-alive"
            | "origin"
            | "referer"
            | "set-cookie"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
            | "via"
    )
}

/// A forbidden method (Fetch §2.2.1): `CONNECT`, `TRACE`, or
/// `TRACK`, byte-case-insensitive. `pub(crate)` in M170: the
/// `Request` constructor validates methods against this same
/// predicate (never a second copy).
pub(crate) fn is_forbidden_method(method: &str) -> bool {
    method.eq_ignore_ascii_case("connect")
        || method.eq_ignore_ascii_case("trace")
        || method.eq_ignore_ascii_case("track")
}

/// Fetch §2.2.2 "get, decode, and split" (live text, confirmed
/// 2026-12-06): split a header value on commas OUTSIDE quoted
/// strings, trim HTTP tab/space at each end, and return every
/// item — INCLUDING empty ones and INCLUDING the quotes around a
/// quoted item. The spec's own examples pin this: `A: "1,2", 3`
/// → « `"1,2"`, `"3"` » (quotes kept, so the comma inside the
/// quotes never splits) and `A: nosniff,` → « `nosniff`, `` »
/// (the trailing empty item is kept). The "decode" in the
/// algorithm's name is the isomorphic decoding of step 1, NOT
/// unquoting — a quoted `"TRACE"` parses to the method
/// `"TRACE"` (with quotes), which is NOT a forbidden method.
/// Do NOT reuse `header_list` — it is a naive comma-split with
/// no quote-awareness.
fn get_decode_split(value: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if in_quotes {
            // Inside a quoted string a backslash escapes the
            // next char (Fetch "collect an HTTP quoted string"
            // step 5.5); the raw span — backslash included —
            // is what the algorithm returns.
            cur.push(c);
            if c == '\\' {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            } else if c == '"' {
                in_quotes = false;
            }
        } else if c == '"' {
            cur.push(c);
            in_quotes = true;
        } else if c == ',' {
            push_split_item(&mut out, &mut cur);
        } else {
            cur.push(c);
        }
    }
    push_split_item(&mut out, &mut cur);
    out
}

/// One item of `get_decode_split`: trim HTTP tab/space at both
/// ends and keep the item even when empty (spec example
/// `nosniff,` → « `nosniff`, `` »).
fn push_split_item(out: &mut Vec<String>, cur: &mut String) {
    let item = cur.trim_matches(|c| c == '\t' || c == ' ').to_string();
    cur.clear();
    out.push(item);
}

/// A forbidden request-header (Fetch §2.2.2): a predicate over
/// the (name, value) PAIR, not the name alone. Steps 1–2 are
/// the name-only list (`is_forbidden_header_name`); step 3 is
/// conditional on the value for the three `X-HTTP-Method*`
/// names only: parse the value with `get_decode_split` and
/// forbid when ANY parsed method is a forbidden method.
pub fn is_forbidden_request_header(name: &str, value: &str) -> bool {
    if is_forbidden_header_name(name) {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    if lower == "x-http-method"
        || lower == "x-http-method-override"
        || lower == "x-method-override"
    {
        for method in get_decode_split(value) {
            if is_forbidden_method(&method) {
                return true;
            }
        }
    }
    false
}

/// Drop forbidden headers from a caller-supplied header list,
/// in place. Value-aware (M168): the predicate is over the
/// (name, value) pair, so `X-HTTP-Method-Override: TRACE` is
/// dropped while `...: DELETE` survives. Applied in the binding
/// before the hook call — the engine's `Origin` (added after
/// this strip) always wins over any caller-set `Origin`.
pub fn strip_forbidden_headers(headers: &mut Vec<(String, String)>) {
    headers.retain(|(name, value)| !is_forbidden_request_header(name, value));
}

/// A no-CORS-safelisted request-header NAME (Fetch §2.2.2):
/// `Accept`, `Accept-Language`, `Content-Language`,
/// `Content-Type`. (`Range` is NOT here — it is only a
/// privileged no-CORS name, never safelisted.)
pub fn is_no_cors_safelisted_header_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("accept")
        || name.eq_ignore_ascii_case("accept-language")
        || name.eq_ignore_ascii_case("content-language")
        || name.eq_ignore_ascii_case("content-type")
}

/// A no-CORS-safelisted request-header (Fetch §2.2.2): the
/// name must be a no-CORS-safelisted name AND the (name,
/// value) pair must be a CORS-safelisted request-header. This
/// is the `request-no-cors` guard's predicate (Fetch §5.1
/// `Headers.set` step 3): `Content-Type: application/json`
/// fails the pair check even though the name passes, and
/// `Range: bytes=0-99` fails the name check even though its
/// value is a safelisted range.
pub fn is_no_cors_safelisted_header(name: &str, value: &str) -> bool {
    is_no_cors_safelisted_header_name(name) && is_cors_safelisted_header(name, value)
}

/// Apply the `request-no-cors` guard (Fetch §5.1 `Headers.set`
/// step 3 + §5.4 step 33): drop every header that is not a
/// no-CORS-safelisted request-header, silently. Privileged
/// no-CORS names (`Authorization`, `Range`) are dropped too —
/// they fail the name check. Applied in the binding after the
/// forbidden-strip and the default content-type, so the
/// default `text/plain` survives the guard while a caller
/// `Content-Type: application/json` does not.
pub fn strip_non_no_cors_safelisted_headers(headers: &mut Vec<(String, String)>) {
    headers.retain(|(name, value)| is_no_cors_safelisted_header(name, value));
}

/// First value of a response header, case-insensitive name.
/// Header VALUES are compared exactly (after trimming OWS).
pub fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// All values of a (possibly repeated) response header,
/// comma-split, trimmed, lowercased — for
/// `Access-Control-Allow-Methods`, `Access-Control-Allow-
/// Headers`, and `Access-Control-Expose-Headers`.
pub fn header_list(headers: &[(String, String)], name: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (k, v) in headers {
        if k.eq_ignore_ascii_case(name) {
            for item in v.split(',') {
                let item = item.trim().to_ascii_lowercase();
                if !item.is_empty() {
                    out.push(item);
                }
            }
        }
    }
    out
}

/// The CORS check (Fetch Standard §4.10), the 5-step core:
/// 1. `Access-Control-Allow-Origin` must be present (`null` ≠
///    the string `"null"` — a literal `"null"` value never
///    matches a serialized origin).
/// 2. If credentials mode is NOT `include` and the value is
///    `*` → pass.
/// 3. If the serialized origin ≠ the header value → fail.
/// 4. If credentials mode is not `include` → pass.
/// 5. If `include`: `Access-Control-Allow-Credentials: true`
///    is REQUIRED, else fail.
/// `origin` is the serialized document origin (scheme + host +
/// effective port, no trailing slash, no path). Returns `Ok`
/// or the full `TypeError` message (`"CORS check failed: …"`).
pub fn cors_check(
    origin: &str,
    credentials_include: bool,
    response_headers: &[(String, String)],
) -> Result<(), String> {
    let Some(allow_origin) = header_value(response_headers, "access-control-allow-origin") else {
        return Err(
            "CORS check failed: response has no Access-Control-Allow-Origin header".to_string(),
        );
    };
    let allow_origin = allow_origin.trim();
    if !credentials_include && allow_origin == "*" {
        return Ok(());
    }
    if allow_origin != origin {
        return Err(format!(
            "CORS check failed: Access-Control-Allow-Origin {allow_origin:?} does not match origin {origin:?}"
        ));
    }
    if !credentials_include {
        return Ok(());
    }
    match header_value(response_headers, "access-control-allow-credentials") {
        Some(v) if v.trim().eq_ignore_ascii_case("true") => Ok(()),
        _ => Err(
            "CORS check failed: credentials mode is include but response has no Access-Control-Allow-Credentials: true"
                .to_string(),
        ),
    }
}

/// M142: the CORS check for one MODULE fetch, over the whole
/// redirect chain (Fetch §4.4 step 4 + §4.5 step 22 — the plan's
/// §2.5 "final response only" was wrong; the live spec checks
/// EVERY hop, see eval §2.5). `hops` are the redirect responses
/// in order (`RedirectHop.url` = the URL that answered with the
/// redirect); `final_url`/`final_headers` are the final response.
/// Taint is sticky (Fetch §4.1 step 12 + §4.6 step 3, M140 lesson):
/// once ANY hop — including this one — is cross-origin with the
/// document origin, the fetch stays tainted and every subsequent
/// hop's response (including a redirect BACK to the document
/// origin) must pass the §4.10 check. A same-origin fetch (no hop
/// ever cross-origin) never runs the check. `doc_url` is the full
/// document URL; an unparseable one (`about:blank` — opaque origin)
/// serializes to the empty string, so `ACAO: *` still passes for a
/// non-`include` mode (§4.10 step 3) while an echo-origin value
/// fails — the same approximation the `fetch()` path uses for
/// origin-less documents. Returns `Ok` or the `cors_check` message
/// verbatim (`"CORS check failed: …"`).
pub fn cors_check_module_fetch(
    doc_url: &str,
    mode: crate::CredentialsMode,
    hops: &[veyra_net::RedirectHop],
    final_url: &str,
    final_headers: &[(String, String)],
) -> Result<(), String> {
    let origin = veyra_core::parse_url(doc_url)
        .map(|u| u.serialize_origin())
        .unwrap_or_default();
    let include = mode == crate::CredentialsMode::Include;
    let mut tainted = false;
    for hop in hops {
        if !crate::same_origin(&hop.url, doc_url) {
            tainted = true;
        }
        if tainted {
            cors_check(&origin, include, &hop.headers)?;
        }
    }
    if !crate::same_origin(final_url, doc_url) {
        tainted = true;
    }
    if tainted {
        cors_check(&origin, include, final_headers)?;
    }
    Ok(())
}

/// Build the preflight OPTIONS request headers (Fetch Standard
/// §4.8): `Accept: */*`, `Origin`, `Access-Control-Request-
/// Method`, and `Access-Control-Request-Headers` (comma-joined,
/// NO space after the comma) when there are unsafe headers.
pub fn build_preflight_headers(
    origin: &str,
    method: &str,
    unsafe_header_names: &[String],
) -> Vec<(String, String)> {
    let mut headers = vec![
        ("Accept".to_string(), "*/*".to_string()),
        ("Origin".to_string(), origin.to_string()),
        (
            "Access-Control-Request-Method".to_string(),
            method.to_string(),
        ),
    ];
    if !unsafe_header_names.is_empty() {
        headers.push((
            "Access-Control-Request-Headers".to_string(),
            unsafe_header_names.join(","),
        ));
    }
    headers
}

/// Validate a preflight response (Fetch Standard §4.8) and
/// return the cacheable max-age in seconds on success:
/// status must be ok (200–299); the method must be listed in
/// `Access-Control-Allow-Methods` (or safelisted); every unsafe
/// header must be listed in `Access-Control-Allow-Headers`;
/// wildcard `*` for methods AND headers is REJECTED when
/// credentials mode is `include`. M139: the preflight
/// response's `Access-Control-Allow-Origin` is checked too —
/// Fetch §4.8 runs the §4.10 CORS check on the preflight
/// response (M138 §5.5 left this out; a server whose preflight
/// fails the check must not receive the main request).
/// The CORS-check failure is wrapped as a preflight failure
/// (`"CORS preflight failed: …"`) so it is distinguishable
/// from a main-response check failure. `Access-Control-Max-Age`
/// is parsed when present and valid, else the default 5 s.
pub fn validate_preflight_response(
    origin: &str,
    method: &str,
    unsafe_header_names: &[String],
    credentials_include: bool,
    status: u16,
    response_headers: &[(String, String)],
) -> Result<u64, String> {
    if !(200..300).contains(&status) {
        return Err(format!(
            "CORS preflight failed: preflight response status {status}"
        ));
    }
    let allow_methods = header_list(response_headers, "access-control-allow-methods");
    let method_ok = is_cors_safelisted_method(method)
        || allow_methods.iter().any(|m| m.eq_ignore_ascii_case(method))
        || (!credentials_include && allow_methods.iter().any(|m| m == "*"));
    if !method_ok {
        return Err(format!(
            "CORS preflight failed: method {method} is not in Access-Control-Allow-Methods"
        ));
    }
    let allow_headers = header_list(response_headers, "access-control-allow-headers");
    for name in unsafe_header_names {
        let listed = allow_headers.iter().any(|h| h == name)
            || (!credentials_include && allow_headers.iter().any(|h| h == "*"));
        if !listed {
            return Err(format!(
                "CORS preflight failed: header {name} is not in Access-Control-Allow-Headers"
            ));
        }
    }
    // M139: the preflight response must pass the §4.10 CORS
    // check for this origin (same credentials mode as the main
    // request) — a missing or mismatched `Access-Control-
    // Allow-Origin` fails the preflight, so the main request is
    // never sent.
    if let Err(check_err) = cors_check(origin, credentials_include, response_headers) {
        return Err(format!("CORS preflight failed: {check_err}"));
    }
    let max_age = header_value(response_headers, "access-control-max-age")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(5);
    Ok(max_age)
}

/// Run the CORS preflight for a cross-origin request when one
/// is needed (Fetch §4.1 step 12 + §4.8 + §4.9), through the
/// SAME fetch hook the main request will use, with credentials
/// mode `Omit` (Fetch §4.6 step 3). M151: the orchestration
/// that used to live inline in `fetch()` (`bindings.rs`) is
/// extracted here so `fetch()` and XHR (`xhr_bindings.rs`)
/// share ONE preflight path, ONE cache, and ONE validation —
/// the two callers can never drift apart. The caller supplies
/// the FINAL headers (forbidden headers stripped, default
/// `Content-Type` applied) and the per-document cache; the
/// `Origin` header is NOT part of the decision (it is UA-set,
/// added after). `force_preflight` is the request's
/// use-CORS-preflight flag (set by XHR when an upload
/// listener exists — `upload` is unimplemented in Veyra, so
/// both callers pass `false` today). Returns `Ok` when no
/// preflight is needed, the cache hits, or the preflight
/// passes; `Err` carries the full rejection message
/// (`"CORS preflight failed: …"`), exactly as the old
/// `fetch()`-inline code produced it.
pub fn maybe_preflight(
    hook: &crate::runtime::FetchHook,
    cache: &mut PreflightCache,
    origin: &str,
    url: &str,
    method: &str,
    headers: &[(String, String)],
    credentials_include: bool,
    force_preflight: bool,
) -> Result<(), String> {
    let needs_preflight = force_preflight
        || !is_cors_safelisted_method(method)
        || request_headers_need_preflight(headers);
    if !needs_preflight {
        return Ok(());
    }
    let unsafe_names = cors_unsafe_header_names(headers);
    let key = PreflightCacheKey::new(
        origin.to_string(),
        url.to_string(),
        credentials_include,
        method.to_string(),
        unsafe_names.clone(),
    );
    if cache.lookup(&key) {
        return Ok(());
    }
    let preflight_headers = build_preflight_headers(origin, method, &unsafe_names);
    match hook(
        url,
        "OPTIONS",
        &preflight_headers,
        None,
        crate::CredentialsMode::Omit,
    ) {
        Ok(preflight) => match validate_preflight_response(
            origin,
            method,
            &unsafe_names,
            credentials_include,
            preflight.status,
            &preflight.headers,
        ) {
            Ok(max_age) => {
                cache.store(key, max_age);
                Ok(())
            }
            Err(message) => Err(message),
        },
        Err(message) => Err(format!("CORS preflight failed: {message}")),
    }
}

/// One preflight-cache entry key (Fetch Standard §4.9): the
/// serialized origin, the URL, the credentials flag, the
/// method, and the sorted unsafe header names. Tier 1 uses
/// EXACT-match keys — a request with a SUPERSET of header
/// names re-preflights (stricter than the spec's subset match;
/// extra preflights are safe, never a hole). The network
/// partition key is the cache INSTANCE itself: the cache lives
/// in `SharedDocState` (one per document; a navigation
/// rebuilds the runtime), so entries can never leak across
/// documents.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PreflightCacheKey {
    pub origin: String,
    pub url: String,
    pub credentials_include: bool,
    pub method: String,
    pub header_names: Vec<String>,
}

impl PreflightCacheKey {
    pub fn new(
        origin: String,
        url: String,
        credentials_include: bool,
        method: String,
        mut header_names: Vec<String>,
    ) -> Self {
        header_names.sort();
        header_names.dedup();
        Self {
            origin,
            url,
            credentials_include,
            method,
            header_names,
        }
    }
}

/// The preflight cache (Fetch Standard §4.9): key → expiry
/// instant. Default max-age is 5 s (applied by
/// `validate_preflight_response`, not here). An entry may be
/// dropped early; an expired entry is a miss. `lookup` prunes
/// the expired entry it finds.
#[derive(Debug, Default)]
pub struct PreflightCache {
    entries: HashMap<PreflightCacheKey, Instant>,
}

impl PreflightCache {
    pub fn lookup(&mut self, key: &PreflightCacheKey) -> bool {
        match self.entries.get(key) {
            Some(expiry) if *expiry > Instant::now() => true,
            Some(_) => {
                self.entries.remove(key);
                false
            }
            None => false,
        }
    }

    pub fn store(&mut self, key: PreflightCacheKey, max_age_secs: u64) {
        let expiry = Instant::now() + Duration::from_secs(max_age_secs);
        self.entries.insert(key, expiry);
    }

    /// Test/support hook: how many live entries the cache holds.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

/// The CORS-safelisted response headers (Fetch Standard §4.10
/// adjacent, "CORS filtered response"): the only headers a
/// cross-origin response exposes by default.
pub const CORS_SAFELISTED_RESPONSE_HEADERS: [&str; 7] = [
    "Cache-Control",
    "Content-Language",
    "Content-Length",
    "Content-Type",
    "Expires",
    "Last-Modified",
    "Pragma",
];

/// Filter a cross-origin response's headers to what JS may see:
/// the CORS-safelisted response headers PLUS names listed in
/// `Access-Control-Expose-Headers` (`*` applies only when
/// credentials mode is NOT `include`). Same-origin responses
/// are NOT passed through here — the binding only calls this
/// for cross-origin `mode: 'cors'` responses. The raw
/// `FetchResult` headers are never mutated.
pub fn filter_response_headers(
    headers: &[(String, String)],
    credentials_include: bool,
) -> Vec<(String, String)> {
    let exposed = header_list(headers, "access-control-expose-headers");
    let expose_all = !credentials_include && exposed.iter().any(|h| h == "*");
    headers
        .iter()
        .filter(|(name, _)| {
            !name.eq_ignore_ascii_case("set-cookie")
                && !name.eq_ignore_ascii_case("set-cookie2")
                && (expose_all
                || CORS_SAFELISTED_RESPONSE_HEADERS
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(name))
                || exposed.iter().any(|h| h.eq_ignore_ascii_case(name)))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn safelisted_methods_are_get_head_post_only() {
        assert!(is_cors_safelisted_method("GET"));
        assert!(is_cors_safelisted_method("head"));
        assert!(is_cors_safelisted_method("Post"));
        assert!(!is_cors_safelisted_method("PUT"));
        assert!(!is_cors_safelisted_method("DELETE"));
        assert!(!is_cors_safelisted_method("OPTIONS"));
    }

    #[test]
    fn safelisted_headers_names_and_values() {
        assert!(is_cors_safelisted_header("Accept", "text/html"));
        assert!(is_cors_safelisted_header("Accept-Language", "en-US"));
        assert!(is_cors_safelisted_header("Content-Language", "en"));
        assert!(is_cors_safelisted_header(
            "Content-Type",
            "text/plain;charset=UTF-8"
        ));
        assert!(is_cors_safelisted_header(
            "Content-Type",
            "application/x-www-form-urlencoded"
        ));
        assert!(is_cors_safelisted_header(
            "Content-Type",
            "multipart/form-data; boundary=---"
        ));
        assert!(!is_cors_safelisted_header("Content-Type", "application/json"));
        assert!(!is_cors_safelisted_header("Content-Type", "text/html"));
        assert!(!is_cors_safelisted_header("X-Custom", "1"));
        assert!(!is_cors_safelisted_header("Authorization", "Basic x"));
        // A control byte in a safelisted value makes it unsafe.
        assert!(!is_cors_safelisted_header("Accept", "text/html\x01"));
        // HTAB is fine.
        assert!(is_cors_safelisted_header("Accept", "text/html\t"));
        // M151: a CORS-unsafe punctuation byte in the value
        // makes it unsafe too (live §2.2.2 — the M138 helper
        // missed these).
        assert!(!is_cors_safelisted_header("Accept", "text/html\""));
        assert!(!is_cors_safelisted_header("Accept", "text/html("));
        assert!(!is_cors_safelisted_header("Accept", "text/html: x"));
        assert!(!is_cors_safelisted_header("Accept", "text/html@x"));
        assert!(!is_cors_safelisted_header("Accept", "text/html[x"));
        assert!(!is_cors_safelisted_header("Accept", "text/html\\x"));
        assert!(!is_cors_safelisted_header("Accept", "text/html{x"));
        // ...but `/`, `+`, `~` are NOT unsafe bytes.
        assert!(is_cors_safelisted_header("Accept", "text/html+xml"));
        assert!(is_cors_safelisted_header("Accept", "text/html~x"));
        // M151: `Content-Type` needs the unsafe-byte check as
        // well as the essence check.
        assert!(!is_cors_safelisted_header("Content-Type", "text/plain\""));
        // M151: `Accept-Language` / `Content-Language` use the
        // byte-set check, not the unsafe-byte check.
        assert!(is_cors_safelisted_header("Content-Language", "en-US, fr"));
        assert!(is_cors_safelisted_header("Content-Language", "en;q=0.9"));
        assert!(!is_cors_safelisted_header("Content-Language", "en/US"));
        assert!(!is_cors_safelisted_header("Content-Language", "en+US"));
        assert!(!is_cors_safelisted_header("Accept-Language", "en/US"));
    }

    /// M151: every one of the thirteen §2.2.2 punctuation
    /// bytes is unsafe; the neighbours (`/`, `+`, `~`, `_`,
    /// DEL-adjacent 0x7E) are not.
    #[test]
    fn unsafe_request_header_bytes_include_punctuation() {
        for b in [b'"', b'(', b')', b':', b'<', b'>', b'?', b'@', b'[', b'\\', b']', b'{', b'}']
        {
            let value = format!("a{}b", b as char);
            assert!(
                contains_cors_unsafe_request_header_byte(&value),
                "{value:?} must be unsafe"
            );
        }
        for value in ["text/html", "a/b", "a+b", "a~b", "a_b", "a=b", "a;b", "a,b", "a*b", "é"] {
            assert!(
                !contains_cors_unsafe_request_header_byte(value),
                "{value:?} must be safe"
            );
        }
        // Control bytes + DEL stay unsafe; HTAB stays safe.
        assert!(contains_cors_unsafe_request_header_byte("a\x00b"));
        assert!(contains_cors_unsafe_request_header_byte("a\x1fb"));
        assert!(contains_cors_unsafe_request_header_byte("a\x7fb"));
        assert!(!contains_cors_unsafe_request_header_byte("a\tb"));
    }

    /// M151: Fetch §2.2.2 step 1 — a value longer than 128
    /// bytes is never safelisted, whatever the name.
    #[test]
    fn safelisted_value_128_byte_cap() {
        let ok = "x".repeat(128);
        let big = "x".repeat(129);
        assert!(is_cors_safelisted_header("Accept", &ok));
        assert!(!is_cors_safelisted_header("Accept", &big));
        assert!(!is_cors_safelisted_header("Content-Language", &big));
        assert!(!is_cors_safelisted_header("Content-Type", &big));
        assert!(!is_cors_safelisted_header("Range", &big));
    }

    /// M151: the `request-no-cors` guard drops everything that
    /// is not a no-CORS-safelisted (name, value) pair —
    /// non-safelisted names, privileged names, and safelisted
    /// names with non-safelisted values alike.
    #[test]
    fn no_cors_guard_drops_non_safelisted() {
        assert!(is_no_cors_safelisted_header("Accept", "text/html"));
        assert!(is_no_cors_safelisted_header("Accept-Language", "en-US"));
        assert!(is_no_cors_safelisted_header("Content-Language", "en"));
        assert!(is_no_cors_safelisted_header("Content-Type", "text/plain"));
        assert!(!is_no_cors_safelisted_header("Content-Type", "application/json"));
        assert!(!is_no_cors_safelisted_header("Content-Language", "en/US"));
        assert!(!is_no_cors_safelisted_header("X-Custom", "1"));
        assert!(!is_no_cors_safelisted_header("Authorization", "Bearer x"));
        assert!(!is_no_cors_safelisted_header("Range", "bytes=0-99"));
        let mut headers = h(&[
            ("Accept", "text/html"),
            ("X-Custom", "1"),
            ("Authorization", "Bearer x"),
            ("Content-Type", "application/json"),
            ("Content-Type", "text/plain"),
            ("Range", "bytes=0-99"),
            ("Content-Language", "en"),
        ]);
        strip_non_no_cors_safelisted_headers(&mut headers);
        assert_eq!(
            headers,
            h(&[
                ("Accept", "text/html"),
                ("Content-Type", "text/plain"),
                ("Content-Language", "en"),
            ])
        );
    }

    #[test]
    fn range_safelisted_only_as_bytes_start_end() {
        assert!(is_cors_safelisted_header("Range", "bytes=0-99"));
        assert!(!is_cors_safelisted_header("Range", "bytes=-500"));
        assert!(!is_cors_safelisted_header("Range", "bytes=500-"));
        assert!(!is_cors_safelisted_header("Range", "bytes=0-"));
        assert!(!is_cors_safelisted_header("Range", "items=0-99"));
    }

    #[test]
    fn preflight_needed_for_unsafe_headers_and_1024_rule() {
        assert!(!request_headers_need_preflight(&h(&[
            ("Accept", "text/html"),
            ("Content-Type", "text/plain;charset=UTF-8"),
        ])));
        assert!(request_headers_need_preflight(&h(&[(
            "X-Custom",
            "1"
        )])));
        // M151: a single value over 128 bytes is unsafe by the
        // §2.2.2 step-1 cap, so it preflights on its own now —
        // the 1024-byte total rule is only reachable with MANY
        // short safelisted headers.
        let big = "x".repeat(1025);
        assert!(request_headers_need_preflight(&h(&[("Accept", &big)])));
        let over_cap = "x".repeat(129);
        assert!(request_headers_need_preflight(&h(&[("Accept", &over_cap)])));
        let at_cap = "x".repeat(128);
        assert!(!request_headers_need_preflight(&h(&[("Accept", &at_cap)])));
        // Nine 120-byte safelisted values total 1080 > 1024:
        // preflight. Eight total 960: no preflight.
        let langs: Vec<(String, String)> = (0..9)
            .map(|_| ("Content-Language".to_string(), "x".repeat(120)))
            .collect();
        assert!(request_headers_need_preflight(&langs));
        let langs8: Vec<(String, String)> = (0..8)
            .map(|_| ("Content-Language".to_string(), "x".repeat(120)))
            .collect();
        assert!(!request_headers_need_preflight(&langs8));
    }

    /// M151: the shared preflight orchestration — a safelisted
    /// request never touches the hook, an unsafe one preflights
    /// once and the second identical request hits the cache,
    /// and a denied preflight rejects with the preflight
    /// message (the main request never runs).
    #[test]
    fn maybe_preflight_shares_cache_and_validation() {
        use std::rc::Rc;
        let seen: Rc<std::cell::RefCell<Vec<(String, String)>>> =
            Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen2 = seen.clone();
        let hook: crate::runtime::FetchHook = Rc::new(move |url: &str,
                                                             method: &str,
                                                             _headers: &[(String, String)],
                                                             _body: Option<&[u8]>,
                                                             _cred: crate::CredentialsMode| {
            seen2.borrow_mut().push((url.to_string(), method.to_string()));
            match (url, method) {
                ("http://other.com/put", "OPTIONS") => Ok(crate::runtime::FetchResult {
                    status: 204,
                    headers: vec![
                        ("Access-Control-Allow-Origin".to_string(), "*".to_string()),
                        ("Access-Control-Allow-Methods".to_string(), "PUT".to_string()),
                    ],
                    body: vec![],
                    final_url: url.to_string(),
                    redirected: false,
                }),
                ("http://other.com/put-deny", "OPTIONS") => Ok(crate::runtime::FetchResult {
                    status: 204,
                    headers: vec![
                        ("Access-Control-Allow-Origin".to_string(), "*".to_string()),
                        ("Access-Control-Allow-Methods".to_string(), "GET".to_string()),
                    ],
                    body: vec![],
                    final_url: url.to_string(),
                    redirected: false,
                }),
                _ => Err("unexpected hook call".to_string()),
            }
        });
        let mut cache = PreflightCache::default();
        // Safelisted GET: no hook call at all.
        assert!(maybe_preflight(
            &hook,
            &mut cache,
            "http://example.com",
            "http://other.com/allow",
            "GET",
            &h(&[("Accept", "text/html")]),
            false,
            false,
        )
        .is_ok());
        assert!(seen.borrow().is_empty());
        // Unsafe PUT: one OPTIONS, then the cache holds.
        assert!(maybe_preflight(
            &hook,
            &mut cache,
            "http://example.com",
            "http://other.com/put",
            "PUT",
            &h(&[]),
            false,
            false,
        )
        .is_ok());
        assert!(maybe_preflight(
            &hook,
            &mut cache,
            "http://example.com",
            "http://other.com/put",
            "PUT",
            &h(&[]),
            false,
            false,
        )
        .is_ok());
        assert_eq!(seen.borrow().len(), 1);
        assert_eq!(seen.borrow()[0], ("http://other.com/put".to_string(), "OPTIONS".to_string()));
        // Denied preflight: the error, and no cache entry (a
        // retry preflights again).
        let err = maybe_preflight(
            &hook,
            &mut cache,
            "http://example.com",
            "http://other.com/put-deny",
            "PUT",
            &h(&[]),
            false,
            false,
        )
        .unwrap_err();
        assert!(err.contains("CORS preflight failed"), "message: {err}");
        assert_eq!(seen.borrow().len(), 2);
        let err2 = maybe_preflight(
            &hook,
            &mut cache,
            "http://example.com",
            "http://other.com/put-deny",
            "PUT",
            &h(&[]),
            false,
            false,
        )
        .unwrap_err();
        assert!(err2.contains("CORS preflight failed"), "message: {err2}");
        assert_eq!(seen.borrow().len(), 3, "denied preflight is not cached");
        // force_preflight (the XHR upload-listener flag)
        // preflights even a safelisted GET.
        assert!(maybe_preflight(
            &hook,
            &mut cache,
            "http://example.com",
            "http://other.com/put",
            "GET",
            &h(&[("Accept", "text/html")]),
            false,
            true,
        )
        .is_ok());
        assert_eq!(seen.borrow().len(), 4);
    }

    #[test]
    fn forbidden_names_cover_the_spec_list() {
        for name in [
            "Origin",
            "Cookie",
            "Referer",
            "Host",
            "Connection",
            "Content-Length",
            "Set-Cookie",
            "Sec-Fetch-Site",
            "Proxy-Authorization",
            "Accept-Charset",
            "Accept-Encoding",
            "Access-Control-Request-Headers",
            "Access-Control-Request-Method",
            "Date",
            "DNT",
            "Expect",
            "Keep-Alive",
            "TE",
            "Trailer",
            "Transfer-Encoding",
            "Upgrade",
            "Via",
            "Cookie2",
        ] {
            assert!(is_forbidden_header_name(name), "{name} must be forbidden");
        }
        assert!(!is_forbidden_header_name("X-Custom"));
        assert!(!is_forbidden_header_name("Content-Type"));
        assert!(!is_forbidden_header_name("Authorization"));
        // M152: the match is case-insensitive (the spec list
        // is ASCII case-insensitive — re-verified against live
        // Fetch §2.2.2 text 2026-11-30; the list has not
        // drifted, including the `Proxy-*` / `Sec-*` prefix
        // rules and `Set-Cookie`).
        assert!(is_forbidden_header_name("cOoKiE"));
        assert!(is_forbidden_header_name("ORIGIN"));
        assert!(is_forbidden_header_name("Set-Cookie"));
        let mut headers = h(&[
            ("Origin", "http://evil.example"),
            ("X-Ok", "1"),
            ("Sec-Fetch-Mode", "cors"),
        ]);
        strip_forbidden_headers(&mut headers);
        assert_eq!(headers, h(&[("X-Ok", "1")]));
    }

    #[test]
    fn x_http_method_override_trace_is_forbidden() {
        // Fetch §2.2.2 step 3: `TRACE` is a forbidden method
        // (§2.2.1) in the value of an `X-HTTP-Method*` name.
        // Case-insensitive (byte-case-insensitive method
        // comparison).
        assert!(is_forbidden_request_header(
            "X-HTTP-Method-Override",
            "TRACE"
        ));
        assert!(is_forbidden_request_header(
            "X-HTTP-Method-Override",
            "trace"
        ));
        assert!(is_forbidden_request_header(
            "X-HTTP-Method",
            "CONNECT"
        ));
        assert!(is_forbidden_request_header(
            "X-Method-Override",
            "TRACK"
        ));
    }

    #[test]
    fn x_http_method_override_delete_is_allowed() {
        // `DELETE` is not a forbidden method, so the header
        // survives — this is the whole point of the conditional
        // rule: a name-only check would have dropped it.
        assert!(!is_forbidden_request_header(
            "X-HTTP-Method-Override",
            "DELETE"
        ));
        assert!(!is_forbidden_request_header("X-HTTP-Method", "GET"));
        assert!(!is_forbidden_request_header("X-Method-Override", "FOO"));
    }

    #[test]
    fn x_http_method_override_mixed_list_is_forbidden() {
        // ANY parsed method forbidden → the header is
        // forbidden. Quote-aware split: the comma inside
        // `"GET, TRACE"` never splits, so that whole quoted
        // string is one (non-forbidden) method.
        assert!(is_forbidden_request_header(
            "X-HTTP-Method-Override",
            "GET, TRACE"
        ));
        assert!(is_forbidden_request_header(
            "X-HTTP-Method-Override",
            "DELETE, TRACE"
        ));
        assert!(!is_forbidden_request_header(
            "X-HTTP-Method-Override",
            "\"GET, TRACE\""
        ));
        assert!(!is_forbidden_request_header(
            "X-HTTP-Method-Override",
            "GET, DELETE"
        ));
    }

    #[test]
    fn x_http_method_override_quoted_trace_is_allowed() {
        // LIVE-TEXT CORRECTION of the plan (Fetch
        // §2.2.2 "get, decode, and split" .bs source, read
        // 2026-12-06): the algorithm KEEPS the quotes — its
        // example is `A: "1,2", 3` → « `"1,2"`, `"3"` » — so
        // a quoted `"TRACE"` parses to the method `"TRACE"`
        // (with quotes), which is NOT a forbidden method.
        // The plan's unit test #4 asserted the opposite
        // ("unquote each item (the spec's 'decode')"); the
        // spec's "decode" is the isomorphic decoding of
        // step 1, not unquoting.
        assert!(!is_forbidden_request_header(
            "X-HTTP-Method-Override",
            "\"TRACE\""
        ));
        // And the splitter itself keeps the quotes:
        assert_eq!(
            get_decode_split("\"TRACE\""),
            vec!["\"TRACE\"".to_string()]
        );
        assert_eq!(
            get_decode_split("\"1,2\", 3"),
            vec!["\"1,2\"".to_string(), "3".to_string()]
        );
        // Empty items are kept too (spec example
        // `nosniff,` → « `nosniff`, `` ») — harmless for
        // the predicate, since "" is never a forbidden method.
        assert_eq!(
            get_decode_split("nosniff,"),
            vec!["nosniff".to_string(), "".to_string()]
        );
    }

    #[test]
    fn x_method_override_track_is_forbidden() {
        // The third name, `X-Method-Override`, is covered
        // too — all three `X-HTTP-Method*` names share the
        // conditional rule.
        assert!(is_forbidden_request_header("X-Method-Override", "TRACK"));
        assert!(!is_forbidden_request_header(
            "X-Method-Override",
            "DELETE"
        ));
    }

    #[test]
    fn cors_check_wildcard_origin_and_credentials_matrix() {
        let origin = "http://127.0.0.1:4000";
        // Wildcard passes without credentials, fails with include.
        assert!(cors_check(origin, false, &h(&[("Access-Control-Allow-Origin", "*")])).is_ok());
        assert!(cors_check(origin, true, &h(&[("Access-Control-Allow-Origin", "*")])).is_err());
        // Matching origin passes either way; include needs the
        // Allow-Credentials header.
        assert!(cors_check(
            origin,
            false,
            &h(&[("Access-Control-Allow-Origin", origin)])
        )
        .is_ok());
        assert!(cors_check(
            origin,
            true,
            &h(&[("Access-Control-Allow-Origin", origin)])
        )
        .is_err());
        assert!(cors_check(
            origin,
            true,
            &h(&[
                ("Access-Control-Allow-Origin", origin),
                ("Access-Control-Allow-Credentials", "true"),
            ])
        )
        .is_ok());
        // Non-matching origin fails; missing header fails; the
        // literal string "null" never matches.
        assert!(cors_check(
            origin,
            false,
            &h(&[("Access-Control-Allow-Origin", "http://other.example")])
        )
        .is_err());
        assert!(cors_check(origin, false, &h(&[])).is_err());
        assert!(cors_check(origin, false, &h(&[("Access-Control-Allow-Origin", "null")]))
            .is_err());
        // Header-name matching is case-insensitive; the value is
        // compared exactly after trimming OWS.
        assert!(cors_check(
            origin,
            false,
            &h(&[("ACCESS-CONTROL-ALLOW-ORIGIN", "  http://127.0.0.1:4000  ")])
        )
        .is_ok());
    }

    #[test]
    fn preflight_validation_status_methods_headers_wildcard() {
        // M139: the validator now takes the origin first and
        // checks `Access-Control-Allow-Origin` (see
        // `preflight_allow_origin_checked` below) — the success
        // fixtures here carry `Access-Control-Allow-Origin: *`.
        let origin = "http://example.com";
        // Non-ok status fails.
        assert!(validate_preflight_response(origin, "PUT", &[], false, 404, &h(&[])).is_err());
        // Method must be listed or safelisted.
        let allow_put = h(&[
            ("Access-Control-Allow-Methods", "PUT"),
            ("Access-Control-Allow-Headers", "X-Custom"),
            ("Access-Control-Allow-Origin", "*"),
        ]);
        assert!(validate_preflight_response(
            origin,
            "PUT",
            &["x-custom".to_string()],
            false,
            204,
            &allow_put
        )
        .is_ok());
        assert!(
            validate_preflight_response(
                origin,
                "PUT",
                &[],
                false,
                204,
                &h(&[("Access-Control-Allow-Methods", "GET")])
            )
            .is_err()
        );
        // Safelisted method needs no listing.
        assert!(validate_preflight_response(
            origin,
            "GET",
            &[],
            false,
            204,
            &h(&[
                ("Access-Control-Allow-Methods", "POST"),
                ("Access-Control-Allow-Origin", "*"),
            ])
        )
        .is_ok());
        // Unsafe header must be listed.
        assert!(validate_preflight_response(
            origin,
            "POST",
            &["x-custom".to_string()],
            false,
            204,
            &h(&[("Access-Control-Allow-Methods", "POST")])
        )
        .is_err());
        // Wildcard works without credentials, is rejected with include.
        let star = h(&[
            ("Access-Control-Allow-Methods", "*"),
            ("Access-Control-Allow-Headers", "*"),
            ("Access-Control-Allow-Origin", "*"),
        ]);
        assert!(
            validate_preflight_response(origin, "PUT", &["x-custom".to_string()], false, 204, &star)
                .is_ok()
        );
        assert!(
            validate_preflight_response(origin, "PUT", &["x-custom".to_string()], true, 204, &star)
                .is_err()
        );
        // Max-Age: parsed when present, default 5 otherwise.
        assert_eq!(
            validate_preflight_response(
                origin,
                "PUT",
                &[],
                false,
                204,
                &h(&[
                    ("Access-Control-Allow-Methods", "PUT"),
                    ("Access-Control-Allow-Origin", "*"),
                    ("Access-Control-Max-Age", "600"),
                ])
            )
            .unwrap(),
            600
        );
        assert_eq!(
            validate_preflight_response(
                origin,
                "PUT",
                &[],
                false,
                204,
                &h(&[
                    ("Access-Control-Allow-Methods", "PUT"),
                    ("Access-Control-Allow-Origin", "*"),
                ])
            )
            .unwrap(),
            5
        );
        assert_eq!(
            validate_preflight_response(
                origin,
                "PUT",
                &[],
                false,
                204,
                &h(&[
                    ("Access-Control-Allow-Methods", "PUT"),
                    ("Access-Control-Allow-Origin", "*"),
                    ("Access-Control-Max-Age", "not-a-number"),
                ])
            )
            .unwrap(),
            5
        );
    }

    /// M139: a preflight response with no
    /// `Access-Control-Allow-Origin` at all fails the §4.10
    /// check, even when status, methods, and headers are fine.
    #[test]
    fn preflight_without_allow_origin_rejected() {
        let headers = h(&[
            ("Access-Control-Allow-Methods", "PUT"),
            ("Access-Control-Allow-Headers", "X-Custom"),
        ]);
        let err = validate_preflight_response(
            "http://example.com",
            "PUT",
            &["x-custom".to_string()],
            false,
            204,
            &headers,
        )
        .unwrap_err();
        assert!(err.contains("CORS preflight failed"), "message: {err}");
        assert!(
            err.contains("Access-Control-Allow-Origin"),
            "message: {err}"
        );
    }

    /// M139: `Access-Control-Allow-Origin: *` on the preflight
    /// response does NOT pass the §4.10 check when credentials
    /// mode is `include` — the wildcard is only valid without
    /// credentials.
    #[test]
    fn preflight_wildcard_origin_rejected_with_include() {
        let headers = h(&[
            ("Access-Control-Allow-Methods", "PUT"),
            ("Access-Control-Allow-Headers", "X-Custom"),
            ("Access-Control-Allow-Origin", "*"),
        ]);
        let err = validate_preflight_response(
            "http://example.com",
            "PUT",
            &["x-custom".to_string()],
            true,
            204,
            &headers,
        )
        .unwrap_err();
        assert!(err.contains("CORS preflight failed"), "message: {err}");
        // Same wildcard without credentials passes.
        assert!(validate_preflight_response(
            "http://example.com",
            "PUT",
            &["x-custom".to_string()],
            false,
            204,
            &headers,
        )
        .is_ok());
    }

    /// M139: a preflight response whose `Access-Control-Allow-
    /// Origin` matches the origin (with
    /// `Access-Control-Allow-Credentials: true` when mode is
    /// `include`) passes; a mismatched origin, or `include`
    /// without the credentials header, fails.
    #[test]
    fn preflight_matching_origin_with_include_allowed() {
        let ok_headers = h(&[
            ("Access-Control-Allow-Methods", "PUT"),
            ("Access-Control-Allow-Headers", "X-Custom"),
            ("Access-Control-Allow-Origin", "http://example.com"),
            ("Access-Control-Allow-Credentials", "true"),
        ]);
        assert!(validate_preflight_response(
            "http://example.com",
            "PUT",
            &["x-custom".to_string()],
            true,
            204,
            &ok_headers,
        )
        .is_ok());
        // Mismatched origin fails.
        assert!(validate_preflight_response(
            "http://other.com",
            "PUT",
            &["x-custom".to_string()],
            true,
            204,
            &ok_headers,
        )
        .is_err());
        // `include` without Allow-Credentials fails.
        let no_creds = h(&[
            ("Access-Control-Allow-Methods", "PUT"),
            ("Access-Control-Allow-Headers", "X-Custom"),
            ("Access-Control-Allow-Origin", "http://example.com"),
        ]);
        assert!(validate_preflight_response(
            "http://example.com",
            "PUT",
            &["x-custom".to_string()],
            true,
            204,
            &no_creds,
        )
        .is_err());
    }

    #[test]
    fn preflight_headers_carry_origin_method_and_names() {
        let headers = build_preflight_headers(
            "http://127.0.0.1:4000",
            "PUT",
            &["x-custom".to_string()],
        );
        assert_eq!(
            header_value(&headers, "access-control-request-method"),
            Some("PUT")
        );
        assert_eq!(
            header_value(&headers, "access-control-request-headers"),
            Some("x-custom")
        );
        assert_eq!(
            header_value(&headers, "origin"),
            Some("http://127.0.0.1:4000")
        );
        assert_eq!(header_value(&headers, "accept"), Some("*/*"));
        // No unsafe headers -> no Access-Control-Request-Headers.
        let headers = build_preflight_headers("http://127.0.0.1:4000", "PUT", &[]);
        assert!(header_value(&headers, "access-control-request-headers").is_none());
    }

    #[test]
    fn preflight_cache_hit_miss_and_expiry() {
        let mut cache = PreflightCache::default();
        let key = PreflightCacheKey::new(
            "http://a.example".to_string(),
            "http://b.example/x".to_string(),
            false,
            "PUT".to_string(),
            vec!["x-custom".to_string()],
        );
        assert!(!cache.lookup(&key));
        cache.store(key.clone(), 600);
        assert!(cache.lookup(&key));
        // A different method is a different key.
        let other = PreflightCacheKey::new(
            "http://a.example".to_string(),
            "http://b.example/x".to_string(),
            false,
            "DELETE".to_string(),
            vec!["x-custom".to_string()],
        );
        assert!(!cache.lookup(&other));
        // Header-name order does not matter (sorted in the key).
        let reordered = PreflightCacheKey::new(
            "http://a.example".to_string(),
            "http://b.example/x".to_string(),
            false,
            "PUT".to_string(),
            vec!["x-custom".to_string()],
        );
        assert!(cache.lookup(&reordered));
        assert_eq!(cache.len(), 1);
        // Zero max-age expires immediately.
        cache.store(key.clone(), 0);
        assert!(!cache.lookup(&key));
    }

    #[test]
    fn response_filter_keeps_safelist_and_exposed_only() {
        let headers = h(&[
            ("Content-Type", "application/json"),
            ("X-Secret", "1"),
            ("X-Exposed", "1"),
            ("Access-Control-Expose-Headers", "X-Exposed"),
            ("Cache-Control", "no-cache"),
        ]);
        let filtered = filter_response_headers(&headers, false);
        assert!(filtered.iter().any(|(k, _)| k == "Content-Type"));
        assert!(filtered.iter().any(|(k, _)| k == "Cache-Control"));
        assert!(filtered.iter().any(|(k, _)| k == "X-Exposed"));
        assert!(!filtered.iter().any(|(k, _)| k == "X-Secret"));
        assert!(!filtered
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("access-control-expose-headers")));
        // Expose-Headers: * applies without credentials (all
        // headers pass, including Access-Control-Expose-Headers
        // itself)...
        let star = h(&[
            ("X-Anything", "1"),
            ("Access-Control-Expose-Headers", "*"),
        ]);
        assert_eq!(filter_response_headers(&star, false).len(), 2);
        // ...but NOT with credentials include.
        assert!(filter_response_headers(&star, true).is_empty());
    }

    #[test]
    fn unsafe_header_names_are_lowercased_and_deduped() {
        let names = cors_unsafe_header_names(&h(&[
            ("X-Custom", "1"),
            ("Accept", "text/html"),
            ("X-CUSTOM", "2"),
        ]));
        assert_eq!(names, vec!["x-custom".to_string()]);
    }

    /// M142: the module-fetch check over the redirect chain.
    fn hop(url: &str, headers: &[(&str, &str)]) -> veyra_net::RedirectHop {
        veyra_net::RedirectHop {
            url: url.to_string(),
            status: 302,
            location: None,
            headers: h(headers),
            version: "http/1.1".to_string(),
        }
    }

    #[test]
    fn module_fetch_check_final_only_and_same_origin() {
        use crate::CredentialsMode::*;
        let doc = "http://127.0.0.1:4000/page.html";
        let star = h(&[("Access-Control-Allow-Origin", "*")]);
        // Cross-origin, ACAO * passes (same-origin mode).
        assert!(cors_check_module_fetch(doc, SameOrigin, &[], "http://127.0.0.1:5000/x.js", &star)
            .is_ok());
        // Cross-origin, no ACAO fails with the verbatim message.
        let err = cors_check_module_fetch(doc, SameOrigin, &[], "http://127.0.0.1:5000/x.js", &h(&[]))
            .unwrap_err();
        assert!(err.contains("CORS check failed"), "message: {err}");
        // Same-origin, no ACAO at all: no check runs, passes.
        assert!(cors_check_module_fetch(doc, SameOrigin, &[], "http://127.0.0.1:4000/x.js", &h(&[]))
            .is_ok());
        // Same-origin mode + ACAO * passes; include + ACAO * fails.
        assert!(cors_check_module_fetch(doc, Include, &[], "http://127.0.0.1:5000/x.js", &star)
            .is_err());
        // Include + echo origin + ACAC passes; without ACAC fails.
        let echo = h(&[
            ("Access-Control-Allow-Origin", "http://127.0.0.1:4000"),
            ("Access-Control-Allow-Credentials", "true"),
        ]);
        assert!(cors_check_module_fetch(doc, Include, &[], "http://127.0.0.1:5000/x.js", &echo)
            .is_ok());
        let echo_no_acac = h(&[("Access-Control-Allow-Origin", "http://127.0.0.1:4000")]);
        assert!(cors_check_module_fetch(doc, Include, &[], "http://127.0.0.1:5000/x.js", &echo_no_acac)
            .is_err());
        // Mismatched ACAO fails under either mode.
        let mismatch = h(&[("Access-Control-Allow-Origin", "https://example.invalid")]);
        assert!(cors_check_module_fetch(doc, SameOrigin, &[], "http://127.0.0.1:5000/x.js", &mismatch)
            .is_err());
    }

    #[test]
    fn module_fetch_check_walks_every_hop_with_sticky_taint() {
        use crate::CredentialsMode::*;
        let doc = "http://127.0.0.1:4000/page.html";
        let star = h(&[("Access-Control-Allow-Origin", "*")]);
        // A redirect hop WITHOUT ACAO fails even when the final
        // response carries ACAO * (Fetch §4.4 step 4 runs before
        // the redirect handling in step 6).
        let bad_hop = hop("http://127.0.0.1:5000/r.js", &[]);
        assert!(cors_check_module_fetch(
            doc,
            SameOrigin,
            &[bad_hop],
            "http://127.0.0.1:5000/x.js",
            &star
        )
        .is_err());
        // Every hop clean: passes.
        let good_hop = hop("http://127.0.0.1:5000/r.js", &[("Access-Control-Allow-Origin", "*")]);
        assert!(cors_check_module_fetch(
            doc,
            SameOrigin,
            &[good_hop],
            "http://127.0.0.1:5000/x.js",
            &star
        )
        .is_ok());
        // Redirect BACK to the document origin stays checked
        // (sticky taint): the final same-origin hop without ACAO
        // fails after a cross-origin hop.
        let x_hop = hop("http://127.0.0.1:5000/r.js", &[("Access-Control-Allow-Origin", "*")]);
        assert!(cors_check_module_fetch(
            doc,
            SameOrigin,
            &[x_hop],
            "http://127.0.0.1:4000/x.js",
            &h(&[])
        )
        .is_err());
        // Same-origin hop first, then cross-origin final: the
        // final is checked (taint acquired at the final hop).
        let same_hop = hop("http://127.0.0.1:4000/r.js", &[]);
        assert!(cors_check_module_fetch(
            doc,
            SameOrigin,
            &[same_hop.clone()],
            "http://127.0.0.1:5000/x.js",
            &h(&[])
        )
        .is_err());
        assert!(cors_check_module_fetch(
            doc,
            SameOrigin,
            &[same_hop.clone()],
            "http://127.0.0.1:5000/x.js",
            &star
        )
        .is_ok());
        // All-same-origin chain, no ACAO anywhere: never checked.
        assert!(cors_check_module_fetch(
            doc,
            SameOrigin,
            &[same_hop],
            "http://127.0.0.1:4000/x.js",
            &h(&[])
        )
        .is_ok());
    }

    #[test]
    fn module_fetch_check_include_from_opaque_origin_never_passes_star() {
        use crate::CredentialsMode::*;
        let star = h(&[("Access-Control-Allow-Origin", "*")]);
        // Opaque document origin + include: the `*` shortcut
        // (§4.10 step 2) applies only when the credentials mode
        // is NOT `include`; an opaque origin matches no ACAO
        // value, so the check fails.
        assert!(cors_check_module_fetch(
            "about:blank",
            Include,
            &[],
            "http://127.0.0.1:5000/x.js",
            &star
        )
        .is_err());
        // Same-origin final + include + no ACAO: tainting is
        // `basic`, so §4.10 never runs — passes.
        assert!(cors_check_module_fetch(
            "http://127.0.0.1:4000/page.html",
            Include,
            &[],
            "http://127.0.0.1:4000/x.js",
            &h(&[])
        )
        .is_ok());
    }

    #[test]
    fn module_fetch_check_include_checks_every_hop() {
        use crate::CredentialsMode::*;
        let doc = "http://127.0.0.1:4000/page.html";
        let echo_acac = h(&[
            ("Access-Control-Allow-Origin", "http://127.0.0.1:4000"),
            ("Access-Control-Allow-Credentials", "true"),
        ]);
        // A cross-origin hop WITHOUT ACAC fails under include
        // even when the final response is clean.
        let bad_hop = hop(
            "http://127.0.0.1:5000/r.js",
            &[("Access-Control-Allow-Origin", "http://127.0.0.1:4000")],
        );
        assert!(cors_check_module_fetch(
            doc,
            Include,
            &[bad_hop],
            "http://127.0.0.1:5000/x.js",
            &echo_acac
        )
        .is_err());
        // The same hop WITH echo + ACAC passes.
        let good_hop = hop(
            "http://127.0.0.1:5000/r.js",
            &[
                ("Access-Control-Allow-Origin", "http://127.0.0.1:4000"),
                ("Access-Control-Allow-Credentials", "true"),
            ],
        );
        assert!(cors_check_module_fetch(
            doc,
            Include,
            &[good_hop],
            "http://127.0.0.1:5000/x.js",
            &echo_acac
        )
        .is_ok());
    }

    #[test]
    fn module_fetch_check_opaque_document_origin() {
        use crate::CredentialsMode::*;
        // about:blank has no serializable origin: ACAO * still
        // passes for a non-include mode (§4.10 step 2 — the `*`
        // shortcut), an echo value fails (an opaque origin matches
        // nothing).
        let star = h(&[("Access-Control-Allow-Origin", "*")]);
        assert!(cors_check_module_fetch(
            "about:blank",
            SameOrigin,
            &[],
            "http://127.0.0.1:5000/x.js",
            &star
        )
        .is_ok());
        assert!(cors_check_module_fetch(
            "about:blank",
            SameOrigin,
            &[],
            "http://127.0.0.1:5000/x.js",
            &h(&[("Access-Control-Allow-Origin", "http://127.0.0.1:5000")])
        )
        .is_err());
    }
}
