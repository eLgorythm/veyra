//! Request interception (M50): the hook types the resource loader
//! consults before fetching, and the CDP Fetch `urlPattern` matcher.
//!
//! The types live in `veyra-resource` (not `veyra-engine-api`) because
//! the *loader* consults the hook — and engine-api depends on this
//! crate, never the reverse. `veyra-engine-api` re-exports them.
//!
//! The engine is synchronous and the interception decision comes from
//! a CDP client, so the hook is a BLOCKING question: the engine thread
//! calls it and waits for the decision. The hook is installed by the
//! automation server (which owns the client connection) for one
//! navigation at a time; when no hook is installed the loader behaves
//! exactly as before (no pause, no id minting, no pattern matching).
//!
//! M61: one hook, consulted TWICE per request — once before the
//! fetch (the `Request` phase, M50) and once after the response
//! arrives (the `Response` phase). The response pause gates
//! CONSUMPTION, not the wire: the engine's HTTP client returns a
//! complete `HttpResponse`, so the response is already in memory
//! when the hook is consulted the second time; the decision only
//! decides what the engine does with it. The query carries a
//! phase discriminator and, for the response phase, the response
//! payload — the server builds the blocked `responseStarted`
//! event from it, and the decision (`ContinueResponse`) only
//! carries the fields the spec lets a client change (status,
//! headers) plus the shared `Fulfill` / `Fail`.

/// The interception phase a query belongs to (M61): `Request`
/// is the M50 pre-fetch consult, `Response` the post-response
/// consult. M64 adds `Auth`: the consult after a 401 response
/// carrying `WWW-Authenticate` arrives — the pause that lets a
/// driver supply credentials before the engine retries. The
/// hook is consulted once per phase per request (a
/// request-phase `Fulfill` still gets a response-phase consult
/// — the synthetic response is a response too — and a
/// request-phase `Fail` gets none, because no response
/// exists; an auth consult happens at most once per request
/// — a credential retry that 401s again loads as a normal
/// document, never pauses a second time).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterceptPhase {
    Request,
    Response,
    Auth,
}

/// The response a `Response`-phase query carries (M61): the
/// fields the server needs to build the blocked
/// `responseStarted` event and the engine needs to apply the
/// decision. `redirect_count` is the FINAL hop count (the
/// number of redirects the client followed for this request);
/// `body_len` is the received body length (`encodedDataLength`
/// in the event). `version` is the negotiated HTTP version
/// string (`"http/1.1"` / `"http/2"`); a synthetic (fulfilled)
/// response carries the conventional `"http/1.1"`.
#[derive(Debug, Clone)]
pub struct InterceptResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub from_cache: bool,
    pub version: String,
    pub redirect_count: u32,
    pub body_len: usize,
}

/// One intercepted request: what the engine was about to fetch.
/// `network_request_id` is the Network requestId the driver's
/// `Network.requestWillBeSent` already carried (the engine records +
/// fires it live *before* consulting the hook — the driver buffers a
/// pause whose willBeSent has not arrived, and the engine cannot emit
/// it while blocked in the hook, so the order is load-bearing).
/// `headers` are the headers the client *would* send (`user-agent` +
/// `accept: */*`); a `Continue` override replaces same-name entries.
/// For a `Response`-phase query `headers` is empty (the request
/// already went out — its headers are not the question) and
/// `response` carries the response instead.
#[derive(Debug, Clone)]
pub struct InterceptQuery {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    /// CDP resource type name: `"Document"`, `"Stylesheet"`,
    /// `"Script"`, `"Image"`, `"Other"`.
    pub resource_type: String,
    pub network_request_id: String,
    /// M61: which consult this is. `Request` = pre-fetch,
    /// `Response` = post-response.
    pub phase: InterceptPhase,
    /// M61: the response, present exactly when
    /// `phase == Response` — and, since M64, when
    /// `phase == Auth` too (the Auth consult carries the
    /// 401's response so the server can build the blocked
    /// `authRequired` event from it).
    pub response: Option<InterceptResponse>,
    /// M64: the parsed `WWW-Authenticate` challenges,
    /// present exactly when `phase == Auth` — `(scheme,
    /// realm)` pairs in the order the server sent them
    /// (spec §7.5.4.1; realm defaults to `""` when the
    /// challenge carries none). Empty for every other
    /// phase.
    pub auth_challenges: Vec<(String, String)>,
}

/// The client's answer to an `InterceptQuery`.
#[derive(Debug, Clone)]
pub enum InterceptDecision {
    /// Let the fetch proceed, optionally re-targeted / re-headed.
    /// `method` other than `"GET"` and a `post_data` are refused
    /// honestly by the caller (the engine only ever sends GET) —
    /// they are carried here so the refusal is explicit, not silent.
    /// At the response phase only the plain form (all `None`) is
    /// meaningful — the request already went out, so a
    /// re-target / re-head cannot apply; the dispatch layer
    /// rejects a `continueRequest` at response phase before it
    /// ever becomes a decision, and the closed-channel default
    /// is the plain form.
    Continue {
        url: Option<String>,
        method: Option<String>,
        headers: Option<Vec<(String, String)>>,
        post_data: Option<Vec<u8>>,
    },
    /// M61: continue a RESPONSE-phase pause, optionally
    /// overriding the status and/or the headers — the body
    /// still comes from the network (the spec's `"incomplete"`
    /// resume). `headers`, when present, REPLACES the response's
    /// header list entirely (spec "update the response" step 9:
    /// "Set response's header list to headers") — absent means
    /// keep the received headers. `status`, when present, must
    /// be 1..=999 (validated by the server). A
    /// `ContinueResponse` arriving at the request phase is a
    /// programming error — the dispatch layer rejects the
    /// command there — and the engine refuses it honestly
    /// instead of silently continuing.
    ContinueResponse {
        status: Option<u16>,
        headers: Option<Vec<(String, String)>>,
    },
    /// M64: answer an `Auth`-phase pause. `Some((username,
    /// password))` = retry the SAME request with an
    /// `Authorization: Basic <base64(user:pass)>` header — but
    /// ONLY when the challenges include a Basic one; a
    /// Digest-only challenge resumes with the 401 (Tier 2:
    /// never a silent Basic attempt — the engine checks the
    /// challenges, it does not trust the decision alone).
    /// `None` = resume with the 401 response as received
    /// (covers both spec actions `default` and `cancel`,
    /// which are observably identical in Veyra: neither sets
    /// credentials — §7.5.5.5's `default` has no
    /// credential-setting step). A `ContinueWithAuth`
    /// arriving at the request or response phase is a
    /// programming error — the dispatch layer rejects the
    /// command there — and the engine refuses it honestly.
    ContinueWithAuth {
        credentials: Option<(String, String)>,
    },
    /// Answer without touching the network. The body still flows
    /// through the loader's MIME/caps checks — fulfilled bytes are
    /// data, not a bypass. `response_phrase` is accepted by the
    /// server but NOT carried: the engine derives `statusText` from
    /// the code (its `response_json` table), so a phrase would be
    /// dead data here.
    Fulfill {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
    /// Refuse the fetch. The string is the CDP `Fetch` error reason
    /// (`"Aborted"`, `"Failed"`, …); `"Aborted"` maps to
    /// `NetError::Aborted` (`net::ERR_ABORTED`), anything else to
    /// `NetError::Io` (`net::ERR_FAILED`).
    Fail { error_reason: String },
}

impl InterceptDecision {
    /// The plain continue: fetch exactly what was asked for.
    pub fn cont() -> Self {
        InterceptDecision::Continue {
            url: None,
            method: None,
            headers: None,
            post_data: None,
        }
    }
}

/// A blocking interception question, installed by the automation
/// server for one navigation. `FnMut` mirrors `NavigationHook`; the
/// closure sends the pause to the client and blocks on the decision
/// channel. `Send` because the hook may be moved into the loader
/// (same thread — the engine is single-threaded — but the trait
/// object must still be `Send` for the `Box` to cross the
/// engine/loader boundary).
pub type InterceptionHook = Box<dyn FnMut(InterceptQuery) -> InterceptDecision + Send>;

/// Chrome CDP Fetch `urlPattern` matching: `*` matches any sequence
/// (including empty), `?` matches exactly one character, everything
/// else matches literally. Consecutive `*` collapse to one. There is
/// no other syntax — notably no `**` special case and no character
/// classes. An empty pattern matches only the empty URL. Playwright
/// always sends the single catch-all `"*"` (per-route filtering is
/// driver-side); this matcher exists for raw CDP clients.
pub fn url_pattern_matches(pattern: &str, url: &str) -> bool {
    // Collapse consecutive `*` first: `**` is two `*` in a row, and
    // the matcher below treats each `*` independently — collapsing
    // keeps the backtracking bounded and the semantics identical.
    let mut pat: Vec<char> = Vec::with_capacity(pattern.len());
    for c in pattern.chars() {
        if c == '*' && pat.last() == Some(&'*') {
            continue;
        }
        pat.push(c);
    }
    let text: Vec<char> = url.chars().collect();
    // Classic glob match with backtracking on `*`: `star` is the
    // index just past the last `*` seen, `retry` the text index to
    // resume from when a later literal fails.
    let (mut p, mut t) = (0usize, 0usize);
    let (mut star, mut retry) = (usize::MAX, 0usize);
    while t < text.len() {
        if p < pat.len() && (pat[p] == '?' || pat[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pat.len() && pat[p] == '*' {
            star = p;
            retry = t;
            p += 1;
        } else if star != usize::MAX {
            p = star + 1;
            retry += 1;
            t = retry;
        } else {
            return false;
        }
    }
    while p < pat.len() && pat[p] == '*' {
        p += 1;
    }
    p == pat.len()
}

/// M68: split a challenge-list header value on top-level
/// commas. A comma inside a quoted parameter value does NOT
/// separate (the same quote-aware scan
/// `parse_auth_challenges` used before the refactor — the
/// splitter is now shared so the Digest parser in
/// `digest_auth.rs` reads the same parts).
pub(crate) fn split_challenge_list(value: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = Vec::new();
    let mut in_quotes = false;
    let mut escaped = false;
    let mut start = 0usize;
    for (i, c) in value.char_indices() {
        match c {
            '\\' if in_quotes => escaped = !escaped,
            '"' if !escaped => in_quotes = !in_quotes,
            ',' if !in_quotes => {
                parts.push(&value[start..i]);
                start = i + 1;
            }
            _ => escaped = false,
        }
    }
    parts.push(&value[start..]);
    parts
}

/// M68: scan `name=value` parameters from the text after a
/// challenge scheme (or from a continuation part): the value
/// is a quoted string (with backslash escapes) or a bare
/// token. Names are returned lowercased (auth-param names are
/// case-insensitive per RFC 9110 §4.3); values are returned
/// unquoted/unescaped, as sent. Scanning stops at the first
/// part that is not a `name=value` pair; a stray comma (an
/// unbalanced-quote artefact of the top-level split) is
/// skipped, not misread. This is the exact scanner
/// `parse_auth_challenges` used before the refactor, extracted
/// unchanged so the wire shape keeps its pinned behavior.
pub(crate) fn parse_challenge_params(mut rest: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    while !rest.is_empty() {
        let eq = match rest.find('=') {
            Some(i) => i,
            None => break,
        };
        let name = rest[..eq].trim();
        let after = &rest[eq + 1..];
        let (value, consumed) = if let Some(stripped) = after.strip_prefix('"') {
            let mut val = String::new();
            let mut chars = stripped.char_indices();
            let mut end = stripped.len();
            let mut esc = false;
            for (i, c) in chars.by_ref() {
                if esc {
                    val.push(c);
                    esc = false;
                } else if c == '\\' {
                    esc = true;
                } else if c == '"' {
                    end = i;
                    break;
                } else {
                    val.push(c);
                }
            }
            (val, eq + 1 + 1 + end + 1)
        } else {
            let token_end = after
                .find(|c: char| c.is_whitespace() || c == ',')
                .unwrap_or(after.len());
            (after[..token_end].to_string(), eq + 1 + token_end)
        };
        out.push((name.to_ascii_lowercase(), value));
        rest = rest[consumed.min(rest.len())..].trim_start();
        // A stray comma inside one part means the
        // top-level split missed it (unbalanced quotes);
        // stop rather than misreading the rest.
        if let Some(stripped) = rest.strip_prefix(',') {
            rest = stripped.trim_start();
        }
    }
    out
}

/// M64: parse a `WWW-Authenticate` (or `Proxy-Authenticate`)
/// header value into `(scheme, realm)` challenges, in the
/// order sent (spec §7.5.4.1 "extract challenges" steps, RFC
/// 9110 §4.3 challenge-list grammar). A challenge is
/// `Scheme param=value ...`; challenges are comma-separated,
/// parameter values are `token`s or `"quoted-string"`s (a
/// comma inside quotes does NOT separate). Only `realm` is
/// kept — the other parameters (e.g. Digest `nonce`) are
/// dropped; a challenge without a `realm` carries `""`.
/// Unparseable input yields no challenges for that part
/// (a value with NO parseable challenge pauses nothing —
/// the engine only consults the auth phase when at least
/// one challenge survives). The scheme is kept as sent
/// (case preserved; callers compare case-insensitively).
/// M68: rebuilt on the shared `split_challenge_list` +
/// `parse_challenge_params` helpers — behavior unchanged
/// (the pre-refactor tests pin it).
pub fn parse_auth_challenges(value: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for part in split_challenge_list(value) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        // The scheme is the first token (up to whitespace);
        // a part with no token at all is not a challenge.
        let scheme_end = part.find(|c: char| c.is_whitespace()).unwrap_or(part.len());
        let scheme = &part[..scheme_end];
        if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || "-.!#$%&'*+^_`|~".contains(c)) {
            continue;
        }
        let mut realm = String::new();
        for (name, value) in parse_challenge_params(part[scheme_end..].trim_start()) {
            if name == "realm" && realm.is_empty() {
                realm = value;
            }
        }
        out.push((scheme.to_string(), realm));
    }
    out
}
/// M64: build the `Authorization: Basic <base64(user:pass)>`
/// header value for a credential retry, over the existing
/// `encode_base64` (image.rs — no new dependency).
/// `user:pass` is UTF-8 bytes, as the spec's
/// `AuthCredentials` are text.
pub fn basic_auth_header(username: &str, password: &str) -> String {
    format!(
        "Basic {}",
        crate::image::encode_base64(format!("{username}:{password}").as_bytes())
    )
}

#[cfg(test)]
mod tests {
    use super::url_pattern_matches as m;

    #[test]
    fn url_pattern_catch_all_matches_everything() {
        assert!(m("*", "https://example.com/"));
        assert!(m("*", ""));
        assert!(m("*", "data:text/html,hi"));
    }

    #[test]
    fn url_pattern_exact_and_wildcards() {
        assert!(m("https://example.com/", "https://example.com/"));
        assert!(!m("https://example.com/", "https://example.com/x"));
        assert!(m("https://example.com/*", "https://example.com/a/b?c=1"));
        assert!(!m("https://example.com/*.png", "https://example.com/a.jpg"));
        assert!(m("https://example.com/*.png", "https://example.com/a.png"));
        assert!(m("*.png", "https://example.com/a.png"));
        assert!(!m("*.png", "https://example.com/a.png?x=1"));
        assert!(m("*foo*bar*", "xxfooyybarzz"));
        assert!(!m("*foo*bar*", "xxfooyyqux"));
    }

    #[test]
    fn url_pattern_question_mark_is_one_char() {
        assert!(m("https://example.com/a?c", "https://example.com/abc"));
        assert!(!m("https://example.com/a?c", "https://example.com/ac"));
        assert!(!m("https://example.com/a?c", "https://example.com/abbc"));
        assert!(m("?", "x"));
        assert!(!m("?", ""));
        assert!(!m("?", "xy"));
    }

    #[test]
    fn url_pattern_double_star_collapses() {
        assert!(m("**/a.png", "https://example.com/a.png"));
        assert!(m("a***b", "axxb"));
        assert!(!m("a***b", "axx"));
    }

    #[test]
    fn url_pattern_empty_and_star_only_edges() {
        assert!(m("", ""));
        assert!(!m("", "x"));
        assert!(m("*/", "https://example.com/"));
        assert!(!m("*/", "https://example.com"));
    }

    // M64: WWW-Authenticate challenge parsing.
    #[test]
    fn parse_auth_challenges_basic_with_realm() {
        let got = super::parse_auth_challenges("Basic realm=\"Veyra\"");
        assert_eq!(got, vec![("Basic".to_string(), "Veyra".to_string())]);
    }

    #[test]
    fn parse_auth_challenges_multiple_in_order() {
        let got = super::parse_auth_challenges(
            "Basic realm=\"A\", Digest realm=\"B\", nonce=\"abc123\", opaque=\"x\"",
        );
        assert_eq!(
            got,
            vec![
                ("Basic".to_string(), "A".to_string()),
                ("Digest".to_string(), "B".to_string()),
            ]
        );
    }

    #[test]
    fn parse_auth_challenges_no_realm_is_empty_realm() {
        let got = super::parse_auth_challenges("Basic");
        assert_eq!(got, vec![("Basic".to_string(), "".to_string())]);
        let got = super::parse_auth_challenges("Digest nonce=\"n\"");
        assert_eq!(got, vec![("Digest".to_string(), "".to_string())]);
    }

    #[test]
    fn parse_auth_challenges_quoted_comma_and_malformed() {
        let got = super::parse_auth_challenges("Basic realm=\"a,b\"");
        assert_eq!(got, vec![("Basic".to_string(), "a,b".to_string())]);
        assert!(super::parse_auth_challenges("").is_empty());
        assert!(super::parse_auth_challenges("=").is_empty());
        assert!(super::parse_auth_challenges("   ").is_empty());
    }

    #[test]
    fn basic_auth_header_encodes_user_pass() {
        assert_eq!(
            super::basic_auth_header("user", "pass"),
            "Basic dXNlcjpwYXNz"
        );
        assert_eq!(
            super::basic_auth_header("alice", "s3cr3t!"),
            "Basic YWxpY2U6czNjcjN0IQ=="
        );
        assert_eq!(super::basic_auth_header("", ""), "Basic Og==");
    }
}
