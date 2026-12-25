//! Minimal URL parsing and search-query resolution for Veyra Core.
//!
//! This is a small, strict parser for the schemes Veyra understands —
//! not a full WHATWG URL implementation (that is a Phase 3 item). It
//! exists so navigation can classify input without guessing.

use std::fmt;

/// A parsed URL: scheme, host, optional port, path, query.
///
/// M100: the fragment is part of the URL now (`Option<String>` —
/// `Some("")` for a bare trailing `#`). `to_display()` still
/// omits it (fetch-safe — fragments never go on the wire);
/// `to_href()` is the document-URL form, display + `#fragment`.
///
/// M241: userinfo is stored (`username` / `password`, percent-
/// encoded as parsed) so `URL.username/password` and the href
/// form are spec-shaped. `to_display()` — the form used for
/// fetching and cache keying — still never contains
/// credentials; `raw` is the stripped href form (no userinfo).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VeyraUrl {
    pub raw: String,
    pub scheme: String,
    pub username: String,
    pub password: String,
    pub host: String,
    pub port: Option<u16>,
    pub path: String,
    pub query: Option<String>,
    pub fragment: Option<String>,
}

impl VeyraUrl {
    /// `scheme://host[:port]/path?query` (or `scheme:path` for
    /// non-hierarchical URLs). Never includes userinfo.
    /// M100: never includes the fragment either — this is the
    /// fetch-safe form (its callers are untouched).
    pub fn to_display(&self) -> String {
        if self.host.is_empty() {
            format!("{}:{}", self.scheme, self.path)
        } else {
            let host = if self.host.contains(':') && !self.host.starts_with('[') { format!("[{}]", self.host) } else { self.host.clone() };
            let mut out = format!("{}://{}", self.scheme, host);
            if let Some(port) = self.port {
                out.push_str(&format!(":{port}"));
            }
            out.push_str(&self.path);
            if let Some(query) = &self.query {
                out.push('?');
                out.push_str(query);
            }
            out
        }
    }

    /// M100: the document-URL form — `to_display()` plus
    /// `#fragment` when one is present (including a bare `#`
    /// for an empty fragment). Used ONLY where a document URL
    /// is minted (document_url assignment sites + the Location
    /// `href` getter); never for fetching or cache keying.
    pub fn to_href(&self) -> String {
        let base = self.to_display();
        let base = if (!self.username.is_empty() || !self.password.is_empty())
            && !self.host.is_empty()
        {
            let userinfo = if self.password.is_empty() {
                self.username.clone()
            } else {
                format!("{}:{}", self.username, self.password)
            };
            match base.split_once("://") {
                Some((scheme, rest)) => format!("{scheme}://{userinfo}@{rest}"),
                None => base,
            }
        } else {
            base
        };
        match &self.fragment {
            Some(fragment) => format!("{base}#{fragment}"),
            None => base,
        }
    }

    /// The href form WITHOUT userinfo (the `raw` diagnostic
    /// form — credentials never land in logs/errors).
    pub fn to_href_stripped(&self) -> String {
        match &self.fragment {
            Some(fragment) => format!("{}#{fragment}", self.to_display()),
            None => self.to_display(),
        }
    }

    /// Default port for the scheme (80 http, 443 https), if known.
    pub fn default_port(&self) -> Option<u16> {
        match self.scheme.as_str() {
            "http" => Some(80),
            "https" => Some(443),
            _ => None,
        }
    }

    /// Effective port: the explicit one, else the scheme default.
    pub fn effective_port(&self) -> Option<u16> {
        self.port.or_else(|| self.default_port())
    }

    /// Serialize this URL's origin (Fetch Standard "serialized
    /// origin"): scheme + host + effective port, no trailing slash,
    /// no path. The port is omitted when it is the scheme default
    /// (80 http, 443 https). M142: the single home for origin
    /// serialization — `bindings.rs`'s private `serialize_origin`
    /// and the resource loader's `Origin` header both call this,
    /// so there is one answer, not two.
    pub fn serialize_origin(&self) -> String {
        let host = if self.host.contains(':') && !self.host.starts_with('[') { format!("[{}]", self.host) } else { self.host.clone() };
            let mut out = format!("{}://{}", self.scheme, host);
        if let Some(port) = self.port {
            if Some(port) != self.default_port() {
                out.push_str(&format!(":{port}"));
            }
        }
        out
    }

    /// Resolve `location` against this URL (RFC 3986 §5.2, simplified):
    /// absolute URLs win as-is; `//host/path` inherits the scheme;
    /// `/path` inherits scheme/host/port; `?query` inherits the path.
    ///
    /// M100: the fragment follows RFC 3986 §5.3 — a fragment-only
    /// ref inherits path/query and SETS the fragment; a ref with
    /// '#' sets its fragment; a ref without '#' CLEARS it (a
    /// redirect `Location` without a fragment therefore drops
    /// the request fragment at this layer — the engine re-attaches
    /// the requested fragment when minting the document URL, which
    /// is the fetch-spec behaviour for fragment-free redirects;
    /// a redirect `Location` WITH a fragment is recorded here but
    /// the client mints `final_url` via `to_display()`, so that
    /// fragment does not reach the document URL yet — follow-up).
    pub fn resolve(&self, location: &str) -> Result<VeyraUrl, UrlError> {
        let location = location.trim();
        if location.is_empty() {
            return Ok(self.clone());
        }
        // Absolute URL (has a scheme before any '/', '?' or '#').
        if let Some(colon) = location.find(':') {
            if !location[..colon].contains(['/', '?', '#']) {
                return parse_url(location);
            }
        }
        if location.starts_with("//") {
            return parse_url(&format!("{}:{location}", self.scheme));
        }
        // M100: split the fragment off FIRST — every branch below
        // works on the fragment-free part, and the resolved URL
        // carries exactly this fragment (or none). `raw` keeps
        // the full reference (diagnostic only).
        let full_ref = location;
        let (location, fragment) = split_fragment(location);
        let (path, query) = if location.is_empty() {
            // Fragment-only reference: the same document
            // (RFC 3986 §5.2.2 — path and query are inherited
            // from the base), with the new fragment set.
            (self.path.clone(), self.query.clone())
        } else if let Some(rest) = location.strip_prefix('?') {
            // Query-only reference: same path, new query.
            let (_, q) = split_query(&format!("?{rest}"));
            (self.path.clone(), q)
        } else if location.starts_with('/') {
            let (p, q) = split_query(location);
            (remove_dot_segments(&p), q)
        } else {
            let (p, q) = split_query(location);
            let base_dir = match self.path.rfind('/') {
                Some(i) => &self.path[..=i],
                None => "/",
            };
            (remove_dot_segments(&format!("{base_dir}{p}")), q)
        };
        Ok(VeyraUrl {
            raw: format!("{}{}", self.to_display(), full_ref),
            scheme: self.scheme.clone(),
            username: self.username.clone(),
            password: self.password.clone(),
            host: self.host.clone(),
            port: self.port,
            path,
            query,
            fragment,
        })
    }
}

/// RFC 3986 §5.2.4 dot-segment removal.
fn remove_dot_segments(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let absolute = path.starts_with('/');
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    let mut result = String::new();
    if absolute {
        result.push('/');
    }
    result.push_str(&out.join("/"));
    // M213: RFC 3986 dot-segment removal preserves a trailing
    // slash ("/sub/" stays "/sub/") — dropping it broke chained
    // resolution against a `<base href="/sub/">` (a.png resolved
    // to /a.png instead of /sub/a.png).
    if (path.ends_with('/') || path.ends_with("/..") || path.ends_with("/."))
        && !result.ends_with('/')
    {
        result.push('/');
    }
    if result.is_empty() {
        result.push('/');
    }
    result
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlError {
    Empty,
    NoScheme,
    InvalidScheme,
    MissingHost,
    InvalidCharacter,
}

impl fmt::Display for UrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UrlError::Empty => write!(f, "empty URL"),
            UrlError::NoScheme => write!(f, "URL has no scheme"),
            UrlError::InvalidScheme => write!(f, "invalid URL scheme"),
            UrlError::MissingHost => write!(f, "URL is missing a host"),
            UrlError::InvalidCharacter => write!(f, "URL contains a control character"),
        }
    }
}

impl std::error::Error for UrlError {}

fn is_valid_scheme(scheme: &str) -> bool {
    let mut chars = scheme.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// M203 (A200-M9): THE secure-context definition — the single
/// potentially-trustworthy rule every consumer shares
/// (`window.isSecureContext`, `crypto.subtle` gating,
/// `navigator.clipboard`). Before M203 `bindings.rs` (M188)
/// and `crypto_bindings.rs` (M84) each had their own and they
/// diverged on `about:`/`file:`/`*.localhost`/`127.0.0.0/8`.
/// Secure Contexts potentially-trustworthy: `https`/`wss`/
/// `file`/`about` schemes, or `http`/`ws` on a loopback host
/// (`localhost`, `*.localhost`, `127.0.0.0/8`, `::1`).
/// Everything else (plain http, `data:`, unparseable, empty)
/// is NOT secure.
pub fn is_secure_context_url(url: &str) -> bool {
    let Ok(url) = parse_url(url) else {
        return false;
    };
    match url.scheme.as_str() {
        "https" | "wss" => !url.host.is_empty(),
        "file" | "about" => true,
        "http" | "ws" => {
            let host = url.host.to_ascii_lowercase();
            host == "localhost"
                || host.ends_with(".localhost")
                || host == "::1"
                || host == "[::1]"
                || (host.split('.').count() == 4
                    && host.split('.').all(|o| o.parse::<u8>().is_ok())
                    && host.starts_with("127."))
        }
        _ => false,
    }
}

/// Parse `input` into a `VeyraUrl`. No scheme inference is done here.
pub fn parse_url(input: &str) -> Result<VeyraUrl, UrlError> {
    let input = input.trim();
    if input.is_empty() {
        return Err(UrlError::Empty);
    }
    if input.chars().any(|c| c.is_control()) {
        return Err(UrlError::InvalidCharacter);
    }
    let colon = input
        .find(':')
        .filter(|&i| {
            // The scheme must come before any '/', '?' or '#'.
            !input[..i].contains(['/', '?', '#'])
        })
        .ok_or(UrlError::NoScheme)?;
    let scheme = input[..colon].to_ascii_lowercase();
    if !is_valid_scheme(&scheme) {
        return Err(UrlError::InvalidScheme);
    }
    let rest = &input[colon + 1..];
    let mut username = String::new();
    let mut password = String::new();
    let mut host = String::new();
    let mut port: Option<u16> = None;
    let path: String;
    let query: Option<String>;
    // M100: the fragment is split off FIRST (on the first '#';
    // `#` alone → `Some("")`), before any path/query split —
    // the cut point is the same one `split_query` used to
    // apply, now recorded instead of dropped.
    let fragment: Option<String>;
    if let Some(after_slashes) = rest.strip_prefix("//") {
        let authority_end = after_slashes
            .find(['/', '?', '#'])
            .unwrap_or(after_slashes.len());
        let authority = &after_slashes[..authority_end];
        // M241: userinfo is kept (username/password, split on
        // the FIRST ':'; earlier '@'s percent-encode to %40 per
        // WHATWG so re-serialization round-trips). Split host
        // and port (IPv6 literals in brackets keep their
        // colons: `[::1]:8080`).
        let hostport = authority.rsplit('@').next().unwrap_or("");
        if let Some(at) = authority.rfind('@') {
            let userinfo = &authority[..at];
            let (user, pass) = match userinfo.split_once(':') {
                Some((u, p)) => (u, p),
                None => (userinfo, ""),
            };
            username = user.replace('@', "%40");
            password = pass.replace('@', "%40");
        }
        let (hostpart, parsed_port) = parse_host_port(hostport);
        // M200 A200-H35: invalid port / forbidden host chars reject.
        if parsed_port.is_none() {
            if let Some(i) = hostport.rfind(':') {
                let ps = &hostport[i + 1..];
                if !hostport.starts_with('[') && !ps.is_empty() {
                    return Err(UrlError::InvalidCharacter);
                }
            }
            if hostport.starts_with('[') {
                if let Some(end) = hostport.find(']') {
                    let rest = &hostport[end + 1..];
                    if rest.len() > 1 {
                        return Err(UrlError::InvalidCharacter);
                    }
                } else {
                    return Err(UrlError::InvalidCharacter);
                }
            }
        }
        port = parsed_port;
        host = hostpart.to_ascii_lowercase();
        if host.chars().any(|c| c.is_whitespace() || c.is_control()
            || matches!(c, '#' | '/' | '?' | '@' | '\\' | '^' | '|' | '<' | '>' | '"' | '`' | '{' | '}'))
        {
            return Err(UrlError::InvalidCharacter);
        }
        if host.is_empty() && matches!(scheme.as_str(), "http" | "https") {
            return Err(UrlError::MissingHost);
        }
        let remainder = &after_slashes[authority_end..];
        let (remainder, frag) = split_fragment(remainder);
        fragment = frag;
        let (path_part, query_part) = split_query(remainder);
        path = if path_part.is_empty() {
            "/".to_string()
        } else {
            path_part
        };
        query = query_part;
    } else {
        let (rest, frag) = split_fragment(rest);
        fragment = frag;
        let (path_part, query_part) = split_query(rest);
        path = path_part;
        query = query_part;
    }
    let mut url = VeyraUrl {
        raw: String::new(),
        scheme,
        username,
        password,
        host,
        port,
        path,
        query,
        fragment,
    };
    url.raw = url.to_href_stripped();
    Ok(url)
}

/// Split an authority's host/port part. A numeric port after the
/// last ':' is kept (only when it fits in a u16); anything else is
/// treated as a bare host, preserving the old lenient behaviour.
/// IPv6 literals (`[::1]:8080`) keep their colons.
fn parse_host_port(hostport: &str) -> (String, Option<u16>) {
    if let Some(bracketed) = hostport.strip_prefix('[') {
        if let Some(end) = bracketed.find(']') {
            let host = &bracketed[..end];
            let rest = &bracketed[end + 1..];
            let port = rest.strip_prefix(':').and_then(|p| p.parse::<u16>().ok());
            return (host.to_string(), port);
        }
        return (hostport.to_string(), None);
    }
    match hostport.rfind(':') {
        Some(i) => {
            let port_str = &hostport[i + 1..];
            match port_str.parse::<u16>() {
                Ok(p) => (hostport[..i].to_string(), Some(p)),
                Err(_) => (hostport[..i].to_string(), None),
            }
        }
        None => (hostport.to_string(), None),
    }
}

/// M100: split `s` on the FIRST '#'. The fragment is `Some("")`
/// for a bare trailing '#', `None` when there is no '#'.
fn split_fragment(s: &str) -> (&str, Option<String>) {
    match s.split_once('#') {
        Some((before, frag)) => (before, Some(encode_fragment(frag))),
        None => (s, None),
    }
}

fn split_query(remainder: &str) -> (String, Option<String>) {
    // Cut off any fragment; split path from query.
    let no_fragment = remainder.split('#').next().unwrap_or("");
    match no_fragment.split_once('?') {
        Some((path, query)) => (path.to_string(), Some(query.to_string())),
        None => (no_fragment.to_string(), None),
    }
}

/// Percent-encode a search query (`application/x-www-form-urlencoded`
/// style: space becomes `+`).
pub fn encode_query(query: &str) -> String {
    let mut out = String::new();
    for byte in query.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Percent-encode a fragment (M174, fixed M183): WHATWG URL fragment percent-encode set = C0 control
/// set (U+0000-001F and >U+007E) plus space, `"`, `<`, `>`, `` ` ``.
/// Everything else passes through, including `#`, `{`, `}`, `|`,
/// `^`, `[`, `]`, `\`, and `%` (already-encoded sequences).
/// Non-ASCII is UTF-8 encoded byte by byte (bytes >0x7E).
pub fn encode_fragment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        let encode = byte <= 0x1F || byte > 0x7E
            || matches!(byte, b' ' | b'"' | b'<' | b'>' | b'`');
        if encode {
            out.push_str(&format!("%{byte:02X}"));
        } else {
            out.push(byte as char);
        }
    }
    out
}

/// Percent-decode `%XX` sequences (invalid sequences are left as-is).
pub fn decode_percent(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
        {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(value) = u8::from_str_radix(hex, 16) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// True when `input` looks like a search query rather than an address:
/// it contains whitespace, or it is a single word with no dot and no
/// `host:port` shape.
pub fn is_search_query(input: &str) -> bool {
    let input = input.trim();
    if input.contains(char::is_whitespace) {
        return true;
    }
    if input.contains('.') {
        return false;
    }
    // `host:port`, e.g. `localhost:8080`, is an address, not a query.
    if let Some((host, port)) = input.split_once(':') {
        if !host.is_empty()
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            && (port.is_empty() || port.chars().all(|c| c.is_ascii_digit()))
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serialize_origin_omits_default_ports() {
        // M142: the single home for origin serialization — scheme
        // + host + effective port, no trailing slash, no path.
        assert_eq!(
            parse_url("http://127.0.0.1:4000/page.html")
                .unwrap()
                .serialize_origin(),
            "http://127.0.0.1:4000"
        );
        assert_eq!(
            parse_url("http://example.com/page.html")
                .unwrap()
                .serialize_origin(),
            "http://example.com"
        );
        assert_eq!(
            parse_url("http://example.com:80/page.html")
                .unwrap()
                .serialize_origin(),
            "http://example.com"
        );
        assert_eq!(
            parse_url("https://example.com:443/page.html")
                .unwrap()
                .serialize_origin(),
            "https://example.com"
        );
        assert_eq!(
            parse_url("https://example.com:8443/page.html")
                .unwrap()
                .serialize_origin(),
            "https://example.com:8443"
        );
    }

    #[test]
    fn parses_hierarchical_and_opaque_urls() {
        let url = parse_url("https://Example.COM:443/a/b?q=1#frag").unwrap();
        assert_eq!(url.scheme, "https");
        assert_eq!(url.host, "example.com");
        assert_eq!(url.path, "/a/b");
        assert_eq!(url.query.as_deref(), Some("q=1"));
        // M100: the fragment is stored, not dropped.
        assert_eq!(url.fragment.as_deref(), Some("frag"));
        assert_eq!(url.to_href(), "https://example.com:443/a/b?q=1#frag");
        // ...but `to_display()` stays fragment-free (fetch-safe).
        assert_eq!(url.to_display(), "https://example.com:443/a/b?q=1");

        let about = parse_url("about:blank").unwrap();
        assert_eq!(about.scheme, "about");
        assert_eq!(about.path, "blank");
        assert_eq!(about.fragment, None);

        assert_eq!(parse_url(""), Err(UrlError::Empty));
        assert_eq!(parse_url("example.com"), Err(UrlError::NoScheme));
        assert_eq!(parse_url("https://"), Err(UrlError::MissingHost));
    }

    #[test]
    fn fragment_parse_and_href() {
        // No fragment → None; bare '#' → Some("").
        assert_eq!(parse_url("https://example.com/a").unwrap().fragment, None);
        let empty = parse_url("https://example.com/a#").unwrap();
        assert_eq!(empty.fragment.as_deref(), Some(""));
        assert_eq!(empty.to_href(), "https://example.com/a#");
        assert_eq!(empty.to_display(), "https://example.com/a");
        // Only the FIRST '#' splits; later ones stay in the fragment.
        let multi = parse_url("https://example.com/a#x#y").unwrap();
        assert_eq!(multi.fragment.as_deref(), Some("x#y"));
        assert_eq!(multi.to_href(), "https://example.com/a#x#y");
        // Fragment on a non-hierarchical URL.
        let data = parse_url("data:text/html,hi#frag").unwrap();
        assert_eq!(data.fragment.as_deref(), Some("frag"));
    }

    #[test]
    fn search_detection_and_encoding() {
        assert!(is_search_query("rust browser"));
        assert!(is_search_query("veyra"));
        assert!(!is_search_query("example.com"));
        assert!(!is_search_query("localhost:8080"));
        assert_eq!(encode_query("rust & web"), "rust+%26+web");
        assert_eq!(decode_percent("hello%20world%21"), "hello world!");
    }

    #[test]
    fn port_parsing_and_display() {
        let url = parse_url("http://127.0.0.1:8080/ok?q=1").unwrap();
        assert_eq!(url.host, "127.0.0.1");
        assert_eq!(url.port, Some(8080));
        assert_eq!(url.effective_port(), Some(8080));
        assert_eq!(url.to_display(), "http://127.0.0.1:8080/ok?q=1");

        let url = parse_url("https://example.com/a").unwrap();
        assert_eq!(url.port, None);
        assert_eq!(url.effective_port(), Some(443));
        assert_eq!(url.to_display(), "https://example.com/a");

        // Userinfo is stripped from the display form.
        let url = parse_url("https://user:secret@example.com/").unwrap();
        assert_eq!(url.host, "example.com");
        assert_eq!(url.to_display(), "https://example.com/");

        // IPv6 literal with port.
        let url = parse_url("http://[::1]:9000/x").unwrap();
        assert_eq!(url.host, "::1");
        assert_eq!(url.port, Some(9000));

        // M200 A200-H35: non-numeric port rejects (WHATWG),
        // was lenient before.
        assert!(parse_url("http://localhost:abc/").is_err());
    }

    #[test]
    fn resolve_relative_references() {
        let base = parse_url("https://example.com/a/b/c?x=1").unwrap();
        assert_eq!(base.resolve("/d/e").unwrap().to_display(), "https://example.com/d/e");
        assert_eq!(
            base.resolve("d").unwrap().to_display(),
            "https://example.com/a/b/d"
        );
        assert_eq!(
            base.resolve("../d").unwrap().to_display(),
            "https://example.com/a/d"
        );
        assert_eq!(
            base.resolve("./d/../e").unwrap().to_display(),
            "https://example.com/a/b/e"
        );
        assert_eq!(
            base.resolve("?y=2").unwrap().to_display(),
            "https://example.com/a/b/c?y=2"
        );
        assert_eq!(
            base.resolve("//other.test/x").unwrap().to_display(),
            "https://other.test/x"
        );
        assert_eq!(
            base.resolve("http://plain.test/").unwrap().to_display(),
            "http://plain.test/"
        );
        assert_eq!(base.resolve("").unwrap(), base);
        // M100: fragment-only — the same document (RFC 3986
        // §5.2.2): path AND query inherited, fragment SET
        // (display form unchanged, href form carries it).
        assert_eq!(
            base.resolve("#frag").unwrap().to_display(),
            "https://example.com/a/b/c?x=1"
        );
        assert_eq!(
            base.resolve("#frag").unwrap().to_href(),
            "https://example.com/a/b/c?x=1#frag"
        );
        assert_eq!(
            base.resolve("#frag").unwrap().fragment.as_deref(),
            Some("frag")
        );
        // A ref WITH '#' sets its fragment; a ref without '#'
        // CLEARS the base's fragment (RFC 3986 §5.3).
        let with_frag = parse_url("https://example.com/a/b/c?x=1#old").unwrap();
        assert_eq!(
            with_frag.resolve("/d").unwrap().fragment,
            None,
            "fragment-free ref clears the fragment"
        );
        assert_eq!(
            with_frag.resolve("/d#new").unwrap().to_href(),
            "https://example.com/d#new"
        );
        assert_eq!(
            with_frag.resolve("?y=2#q").unwrap().to_href(),
            "https://example.com/a/b/c?y=2#q"
        );
        assert_eq!(
            with_frag.resolve("rel#r").unwrap().to_href(),
            "https://example.com/a/b/rel#r"
        );
        // Absolute URLs carry their own fragment (or none).
        assert_eq!(
            base.resolve("http://plain.test/#a").unwrap().to_href(),
            "http://plain.test/#a"
        );
        assert_eq!(
            base.resolve("http://plain.test/").unwrap().fragment,
            None
        );
        // Port is inherited by relative references.
        let local = parse_url("http://127.0.0.1:8080/a/b").unwrap();
        assert_eq!(
            local.resolve("/ok").unwrap().to_display(),
            "http://127.0.0.1:8080/ok"
        );
        assert_eq!(
            local.resolve("c").unwrap().to_display(),
            "http://127.0.0.1:8080/a/c"
        );
    }

    #[test]
    fn m241_userinfo_kept_href_display_stripped() {
        let u = parse_url("http://user:pass@example.com:8080/p?q=1#f").unwrap();
        assert_eq!(u.username, "user");
        assert_eq!(u.password, "pass");
        assert_eq!(u.to_href(), "http://user:pass@example.com:8080/p?q=1#f");
        assert_eq!(u.to_display(), "http://example.com:8080/p?q=1");
        assert_eq!(u.raw, "http://example.com:8080/p?q=1#f");
        assert_eq!(u.serialize_origin(), "http://example.com:8080");
        let bare = parse_url("https://example.com/").unwrap();
        assert_eq!((bare.username.as_str(), bare.password.as_str()), ("", ""));
        // Relative resolution inherits userinfo from the base.
        let rel = u.resolve("/other").unwrap();
        assert_eq!(rel.to_href(), "http://user:pass@example.com:8080/other");
    }

    #[test]
    fn encode_fragment_m174() {
        // M174: the `location.hash` setter parses its input in
        // fragment state — spaces and friends are percent-encoded,
        // URL code points and `%` pass through.
        assert_eq!(encode_fragment(""), "");
        assert_eq!(encode_fragment("section2"), "section2");
        assert_eq!(encode_fragment("a b"), "a%20b");
        assert_eq!(encode_fragment("a#b"), "a#b"); // M183: # not in fragment set
        assert_eq!(encode_fragment("a{b}|c^d[e]\\f"), "a{b}|c^d[e]\\f");
        assert_eq!(encode_fragment("a\u{7f}b\u{1}c"), "a%7Fb%01c");
        assert_eq!(encode_fragment("a\"b<c>d`e"), "a%22b%3Cc%3Ed%60e");
        assert_eq!(encode_fragment("caf\u{e9}"), "caf%C3%A9");
        assert_eq!(encode_fragment("a%20b"), "a%20b");
        assert_eq!(encode_fragment("a/b?c=d"), "a/b?c=d");
    }

    /// M203 A200-M9: the ONE secure-context definition.
    #[test]
    fn m203_secure_context_url() {
        for u in [
            "https://example.com/",
            "wss://example.com/",
            "file:///etc/passwd",
            "about:blank",
            "http://127.0.0.1:9222/page",
            "http://127.0.0.2/",
            "http://localhost:8080/",
            "http://app.localhost/",
            "http://[::1]:3000/",
            "http://user@127.0.0.1/",
            "ws://localhost/",
        ] {
            assert!(is_secure_context_url(u), "{u}");
        }
        for u in [
            "http://example.com/",
            "http://192.168.1.1/",
            "http://[::2]/",
            "http://127.0.0.1.evil.com/",
            "data:text/plain,hi",
            "blob:https://example.com/uuid",
            "",
            "not a url",
            "http://",
            "https:example.com",
        ] {
            assert!(!is_secure_context_url(u), "{u}");
        }
    }

    #[test]
    fn m200_url_validation() {
        assert!(parse_url("http://exa mple/").is_err());
        assert!(parse_url("http://x:99999/").is_err());
        assert!(parse_url("http://x:abc/").is_err());
        assert_eq!(parse_url("http://x/#a b|c").unwrap().to_href(), "http://x/#a%20b|c");
        assert_eq!(parse_url("http://[::1]:9000/").unwrap().to_display(), "http://[::1]:9000/");
        assert_eq!(parse_url("http://user:pass@x/").unwrap().raw, "http://x/");
    }
}
