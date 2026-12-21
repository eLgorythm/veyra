//! HTTP Digest access authentication (M68, RFC 7616 / RFC 2617).
//!
//! The engine answers `WWW-Authenticate: Digest` challenges
//! instead of resuming with the 401. The driver never picks the
//! scheme: the consult sites parse the full challenge here and
//! prefer Digest over Basic when both are offered (RFC 7616
//! §5.6 — preferring the stronger scheme is the correct side
//! of the downgrade risk).
//!
//! Hashing is RustCrypto (`md-5`, `sha2`) — no hand-rolled
//! hashes. The response formulas are pinned against the RFC
//! vectors in the tests below (RFC 7616 §3.9.1 MD5 + SHA-256
//! byte-for-byte, RFC 2617 §3.5, and `-sess` cross-checked
//! against Python `hashlib`).

use sha2::Digest as _;
use veyra_core::VeyraUrl;

use crate::intercept::{parse_challenge_params, split_challenge_list};

/// Digest hash algorithms (RFC 7616 §3.7). The `-sess`
/// variants re-hash HA1 with nonce + cnonce (§3.4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DigestAlgorithm {
    Md5,
    Md5Sess,
    Sha256,
    Sha256Sess,
    Sha512_256,
    Sha512_256Sess,
}

impl DigestAlgorithm {
    /// Parse an `algorithm` challenge parameter,
    /// case-insensitively. `None` = unknown algorithm — the
    /// challenge is unanswerable (the caller falls through to
    /// Basic or resumes with the 401, never a silent attempt).
    fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "md5" => Some(Self::Md5),
            "md5-sess" => Some(Self::Md5Sess),
            "sha-256" => Some(Self::Sha256),
            "sha-256-sess" => Some(Self::Sha256Sess),
            "sha-512-256" => Some(Self::Sha512_256),
            "sha-512-256-sess" => Some(Self::Sha512_256Sess),
            _ => None,
        }
    }

    /// The wire name (RFC 7616 §3.3 examples: `algorithm=MD5`,
    /// `algorithm=SHA-256` — a token, never quoted).
    fn name(&self) -> &'static str {
        match self {
            Self::Md5 => "MD5",
            Self::Md5Sess => "MD5-sess",
            Self::Sha256 => "SHA-256",
            Self::Sha256Sess => "SHA-256-sess",
            Self::Sha512_256 => "SHA-512-256",
            Self::Sha512_256Sess => "SHA-512-256-sess",
        }
    }

    fn is_sess(&self) -> bool {
        matches!(
            self,
            Self::Md5Sess | Self::Sha256Sess | Self::Sha512_256Sess
        )
    }
}

/// One parsed `Digest` challenge: the full parameters the
/// wire `(scheme, realm)` shape drops. A challenge without a
/// `nonce` never reaches this struct (it can never be
/// answered); an unknown `algorithm` is dropped the same way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DigestChallenge {
    pub realm: String,
    pub nonce: String,
    pub opaque: Option<String>,
    pub algorithm: DigestAlgorithm,
    /// Whether the challenge spelled an `algorithm` out: the
    /// `Authorization` header echoes it iff specified (or the
    /// algorithm is not MD5 — same thing in practice, kept as
    /// the plan states it).
    pub algorithm_specified: bool,
    /// `qop` values, lowercased, in the order sent.
    pub qop: Vec<String>,
    pub stale: bool,
    pub charset: Option<String>,
    pub userhash: bool,
}

fn push_digest(
    out: &mut Vec<DigestChallenge>,
    scheme: &str,
    params: Vec<(String, String)>,
) {
    if !scheme.eq_ignore_ascii_case("Digest") {
        return;
    }
    let get = |name: &str| {
        params
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    };
    // A Digest challenge without a `nonce` is unusable — a
    // nonce-less Digest challenge can never be answered.
    let Some(nonce) = get("nonce") else {
        return;
    };
    let (algorithm, algorithm_specified) = match get("algorithm") {
        None => (DigestAlgorithm::Md5, false),
        Some(a) => match DigestAlgorithm::parse(a) {
            Some(algo) => (algo, true),
            // Unknown algorithm: unanswerable. Dropping it
            // here is what makes the selection rule fall
            // through to Basic (if present) or to the 401.
            None => return,
        },
    };
    out.push(DigestChallenge {
        realm: get("realm").unwrap_or("").to_string(),
        nonce: nonce.to_string(),
        opaque: get("opaque").map(str::to_string),
        algorithm,
        algorithm_specified,
        qop: get("qop")
            .map(|q| {
                q.split(',')
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        stale: get("stale").is_some_and(|v| v.eq_ignore_ascii_case("true")),
        charset: get("charset").map(str::to_string),
        userhash: get("userhash").is_some_and(|v| v.eq_ignore_ascii_case("true")),
    });
}

/// Parse a `WWW-Authenticate` header value into its `Digest`
/// challenges, in the order sent, with full parameters.
///
/// Challenge-list grammar (RFC 9110 §4.3) is ambiguous to a
/// plain comma split: the parameters of one challenge are
/// THEMSELVES comma-separated, so `Digest realm="Veyra",
/// nonce="abc"` splits into `Digest realm="Veyra"` and
/// `nonce="abc"`. Grouping rule: a part whose first
/// whitespace-delimited token contains no `=` starts a new
/// challenge (a bare scheme token); any other part is a
/// continuation — more `name=value` params of the challenge
/// it follows. A part that is neither (bad scheme token) is
/// dropped; an orphan param part (no challenge open) is
/// dropped with it.
pub fn parse_digest_challenges(value: &str) -> Vec<DigestChallenge> {
    let mut out = Vec::new();
    let mut current: Option<(String, Vec<(String, String)>)> = None;
    for part in split_challenge_list(value) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let first_end = part
            .find(|c: char| c.is_whitespace())
            .unwrap_or(part.len());
        let first = &part[..first_end];
        if !first.contains('=') {
            // A new challenge — but only if the token is a
            // valid scheme (same check as
            // `parse_auth_challenges`).
            if first.is_empty()
                || !first
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-.!#$%&'*+^_`|~".contains(c))
            {
                continue;
            }
            if let Some((scheme, params)) = current.take() {
                push_digest(&mut out, &scheme, params);
            }
            let params = parse_challenge_params(part[first_end..].trim_start());
            current = Some((first.to_string(), params));
        } else if let Some((_, params)) = current.as_mut() {
            params.extend(parse_challenge_params(part));
        }
    }
    if let Some((scheme, params)) = current.take() {
        push_digest(&mut out, &scheme, params);
    }
    out
}

/// One hash over the algorithm's base function (`-sess`
/// variants reuse the same function — only HA1 differs).
fn hash(algorithm: DigestAlgorithm, bytes: &[u8]) -> Vec<u8> {
    match algorithm {
        DigestAlgorithm::Md5 | DigestAlgorithm::Md5Sess => {
            md5::Md5::digest(bytes).to_vec()
        }
        DigestAlgorithm::Sha256 | DigestAlgorithm::Sha256Sess => {
            sha2::Sha256::digest(bytes).to_vec()
        }
        DigestAlgorithm::Sha512_256 | DigestAlgorithm::Sha512_256Sess => {
            sha2::Sha512_256::digest(bytes).to_vec()
        }
    }
}

/// Lowercase hex (RFC 7616 §3.2: digest values are lowercase).
fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Escape `"` and `\` inside a quoted-string value (RFC 7616
/// §3.4.5). Backslashes first — the replacement must not
/// escape its own escapes.
fn escape_quoted(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Build the `Authorization: Digest ...` header value for one
/// challenge, or `None` when Digest must not be attempted
/// (the caller falls through to Basic or resumes with the
/// 401):
///
/// - `userhash == true` (Tier 2 — no hashed-username support);
/// - `charset` present and not UTF-8 (UTF-8 is the only
///   allowed value, RFC 7616 §4);
/// - a `qop` list present without `auth` in it (i.e.
///   `auth-int`-only — Tier 2).
///
/// Otherwise (RFC 7616 §3.4.1/§3.4.2, RFC 2617 §3.2.2.1):
/// `HA1 = H(username ":" realm ":" password)` (`-sess`:
/// `HA1 = H(HA1_hex ":" nonce ":" cnonce)`),
/// `HA2 = H(method ":" uri)`, `qop=auth`:
/// `response = H(HA1_hex ":" nonce ":00000001:" cnonce
/// ":auth:" HA2_hex)`; no-qop (RFC 2617):
/// `response = H(HA1_hex ":" nonce ":" HA2_hex)`. `nc` is
/// always `"00000001"` — no per-nonce state is kept.
///
/// Field order (plan §3.1, matching the RFC 7616 §3.9.1
/// examples byte-for-byte): `username`, `realm`, `uri`,
/// `algorithm` (iff specified or not MD5), `nonce`, `nc`,
/// `cnonce`, `qop` (iff used), `response`, `opaque` (iff
/// present). Quoted-string parameters are quoted;
/// `algorithm`, `qop` and `nc` are NOT — RFC 7616 §3.5
/// forbids quoted `qop`/`nc`, and the §3.9.1 examples send
/// `algorithm` as a bare token (the plan's "quote all string
/// values" is over-broad here — corrected against the RFC).
/// `nc`/`cnonce` are emitted only with `qop=auth` (without
/// qop they are meaningless — RFC 2617 §3.2.2).
pub fn digest_auth_header(
    challenge: &DigestChallenge,
    username: &str,
    password: &str,
    method: &str,
    uri: &str,
    cnonce: &str,
) -> Option<String> {
    if challenge.userhash {
        return None;
    }
    if let Some(charset) = &challenge.charset {
        if !charset.eq_ignore_ascii_case("UTF-8") {
            return None;
        }
    }
    let use_qop = challenge.qop.iter().any(|q| q == "auth");
    if !challenge.qop.is_empty() && !use_qop {
        return None;
    }
    let ha1_raw = hash(
        challenge.algorithm,
        format!("{username}:{}:{password}", challenge.realm).as_bytes(),
    );
    let mut ha1_hex = to_hex(&ha1_raw);
    if challenge.algorithm.is_sess() {
        ha1_hex = to_hex(&hash(
            challenge.algorithm,
            format!("{ha1_hex}:{}:{cnonce}", challenge.nonce).as_bytes(),
        ));
    }
    let ha2_hex = to_hex(&hash(
        challenge.algorithm,
        format!("{method}:{uri}").as_bytes(),
    ));
    let response_hex = if use_qop {
        to_hex(&hash(
            challenge.algorithm,
            format!("{ha1_hex}:{}:00000001:{cnonce}:auth:{ha2_hex}", challenge.nonce)
                .as_bytes(),
        ))
    } else {
        to_hex(&hash(
            challenge.algorithm,
            format!("{ha1_hex}:{}:{ha2_hex}", challenge.nonce).as_bytes(),
        ))
    };
    let mut out = String::from("Digest ");
    out.push_str(&format!("username=\"{}\", ", escape_quoted(username)));
    out.push_str(&format!("realm=\"{}\", ", escape_quoted(&challenge.realm)));
    out.push_str(&format!("uri=\"{}\", ", escape_quoted(uri)));
    if challenge.algorithm_specified || challenge.algorithm != DigestAlgorithm::Md5 {
        out.push_str(&format!("algorithm={}, ", challenge.algorithm.name()));
    }
    out.push_str(&format!("nonce=\"{}\", ", escape_quoted(&challenge.nonce)));
    if use_qop {
        out.push_str("nc=00000001, ");
        out.push_str(&format!("cnonce=\"{}\", ", escape_quoted(cnonce)));
        out.push_str("qop=auth, ");
    }
    out.push_str(&format!("response=\"{response_hex}\""));
    if let Some(opaque) = &challenge.opaque {
        out.push_str(&format!(", opaque=\"{}\"", escape_quoted(opaque)));
    }
    Some(out)
}

/// A fresh client nonce: 16 bytes from `getrandom`,
/// lowercase hex (32 chars). A `getrandom` failure leaves
/// the buffer zeroed rather than panicking inside the
/// engine's auth path — a zero cnonce is still a valid (if
/// weak) cnonce, and `nc` stays `00000001` either way.
pub fn new_cnonce() -> String {
    let mut buf = [0u8; 16];
    let _ = getrandom::fill(&mut buf);
    to_hex(&buf)
}

/// The Digest `uri` is the request-target: `path` + optional
/// `?query` — never the full URL (RFC 7616 §3.4.6).
pub fn request_target(url: &VeyraUrl) -> String {
    match &url.query {
        Some(q) => format!("{}?{q}", url.path),
        None => url.path.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn challenge_7616(algorithm: DigestAlgorithm, specified: bool) -> DigestChallenge {
        DigestChallenge {
            realm: "http-auth@example.org".to_string(),
            nonce: "7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v".to_string(),
            opaque: Some("FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS".to_string()),
            algorithm,
            algorithm_specified: specified,
            qop: vec!["auth".to_string(), "auth-int".to_string()],
            stale: false,
            charset: None,
            userhash: false,
        }
    }

    const CNONCE_7616: &str = "f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ";

    /// Extract the `response="..."` value from a produced
    /// header (the tests below also assert whole headers
    /// byte-for-byte against the RFC examples).
    fn response_of(header: &str) -> &str {
        let start = header.find("response=\"").unwrap() + "response=\"".len();
        let end = header[start..].find('"').unwrap() + start;
        &header[start..end]
    }

    #[test]
    fn rfc7616_3_9_1_md5_vector_byte_for_byte() {
        // RFC 7616 §3.9.1, MD5 branch. The RFC's Authorization
        // header, whole: field order + quoting match §3.9.1
        // exactly (password "Circle of Life" — lowercase "of";
        // the plan's §2.8 miscased it as "Circle Of Life",
        // which is the RFC 2617 §3.5 password, not this one).
        let header = digest_auth_header(
            &challenge_7616(DigestAlgorithm::Md5, true),
            "Mufasa",
            "Circle of Life",
            "GET",
            "/dir/index.html",
            CNONCE_7616,
        )
        .unwrap();
        assert_eq!(
            header,
            "Digest username=\"Mufasa\", realm=\"http-auth@example.org\", \
             uri=\"/dir/index.html\", algorithm=MD5, \
             nonce=\"7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v\", \
             nc=00000001, cnonce=\"f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ\", \
             qop=auth, response=\"8ca523f5e9506fed4657c9700eebdbec\", \
             opaque=\"FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS\""
        );
    }

    #[test]
    fn rfc7616_3_9_1_sha256_vector_byte_for_byte() {
        let header = digest_auth_header(
            &challenge_7616(DigestAlgorithm::Sha256, true),
            "Mufasa",
            "Circle of Life",
            "GET",
            "/dir/index.html",
            CNONCE_7616,
        )
        .unwrap();
        assert_eq!(
            header,
            "Digest username=\"Mufasa\", realm=\"http-auth@example.org\", \
             uri=\"/dir/index.html\", algorithm=SHA-256, \
             nonce=\"7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v\", \
             nc=00000001, cnonce=\"f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ\", \
             qop=auth, response=\"753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1\", \
             opaque=\"FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS\""
        );
    }

    #[test]
    fn rfc2617_3_5_vector() {
        // RFC 2617 §3.5, verified against the RFC text
        // (rfc-editor.org rfc2617.txt §3.5): password
        // "Circle Of Life" here — capital "Of".
        let challenge = DigestChallenge {
            realm: "testrealm@host.com".to_string(),
            nonce: "dcd98b7102dd2f0e8b11d0f600bfb0c093".to_string(),
            opaque: Some("5ccc069c403ebaf9f0171e9517f40e41".to_string()),
            algorithm: DigestAlgorithm::Md5,
            algorithm_specified: false,
            qop: vec!["auth".to_string(), "auth-int".to_string()],
            stale: false,
            charset: None,
            userhash: false,
        };
        let header = digest_auth_header(
            &challenge,
            "Mufasa",
            "Circle Of Life",
            "GET",
            "/dir/index.html",
            "0a4f113b",
        )
        .unwrap();
        assert_eq!(
            response_of(&header),
            "6629fae49393a05397450978507c4ef1"
        );
        // No algorithm was specified, so none is echoed.
        assert!(!header.contains("algorithm="), "{header}");
    }

    #[test]
    fn sess_variants_cross_checked_against_python_hashlib() {
        // Expected responses computed with Python `hashlib`
        // (stdlib, independent of the Rust crates) from the
        // same §3.9.1 fields + fixed cnonce — do NOT pin a
        // hand-computed value.
        let md5 = digest_auth_header(
            &challenge_7616(DigestAlgorithm::Md5Sess, true),
            "Mufasa",
            "Circle of Life",
            "GET",
            "/dir/index.html",
            CNONCE_7616,
        )
        .unwrap();
        assert_eq!(
            response_of(&md5),
            "e783283f46242139c486a698fec7211d"
        );
        let sha256 = digest_auth_header(
            &challenge_7616(DigestAlgorithm::Sha256Sess, true),
            "Mufasa",
            "Circle of Life",
            "GET",
            "/dir/index.html",
            CNONCE_7616,
        )
        .unwrap();
        assert_eq!(
            response_of(&sha256),
            "2fd51b3a77ad75bad6afad6003e818d767133c46d9e2749e7f5232ae1ea3efd7"
        );
    }

    #[test]
    fn no_qop_response_uses_rfc2617_formula() {
        // Same §3.9.1 fields, no qop: H(HA1:nonce:HA2).
        // Expected value from Python `hashlib`.
        let mut challenge = challenge_7616(DigestAlgorithm::Md5, true);
        challenge.qop = vec![];
        let header = digest_auth_header(
            &challenge,
            "Mufasa",
            "Circle of Life",
            "GET",
            "/dir/index.html",
            CNONCE_7616,
        )
        .unwrap();
        assert_eq!(
            response_of(&header),
            "7b2cc3b30e75b4777ea31027084363fd"
        );
        // No qop means no nc/cnonce on the wire.
        assert!(!header.contains("nc="), "{header}");
        assert!(!header.contains("cnonce="), "{header}");
        assert!(!header.contains("qop="), "{header}");
    }

    #[test]
    fn unsupported_cases_return_none() {
        let base = challenge_7616(DigestAlgorithm::Md5, true);
        // userhash=true (Tier 2).
        let mut c = base.clone();
        c.userhash = true;
        assert!(digest_auth_header(&c, "u", "p", "GET", "/", "x").is_none());
        // auth-int-only qop (Tier 2).
        let mut c = base.clone();
        c.qop = vec!["auth-int".to_string()];
        assert!(digest_auth_header(&c, "u", "p", "GET", "/", "x").is_none());
        // charset other than UTF-8.
        let mut c = base.clone();
        c.charset = Some("ISO-8859-1".to_string());
        assert!(digest_auth_header(&c, "u", "p", "GET", "/", "x").is_none());
        // charset=UTF-8 is accepted.
        let mut c = base.clone();
        c.charset = Some("UTF-8".to_string());
        assert!(digest_auth_header(&c, "u", "p", "GET", "/", "x").is_some());
        let mut c = base.clone();
        c.charset = Some("utf-8".to_string());
        assert!(digest_auth_header(&c, "u", "p", "GET", "/", "x").is_some());
    }

    #[test]
    fn parse_basic_and_digest_in_order() {
        let parsed = parse_digest_challenges(
            "Basic realm=\"Veyra\", Digest realm=\"Veyra\", nonce=\"abc123\", qop=\"auth\"",
        );
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].realm, "Veyra");
        assert_eq!(parsed[0].nonce, "abc123");
        assert_eq!(parsed[0].algorithm, DigestAlgorithm::Md5);
        assert!(!parsed[0].algorithm_specified);
        assert_eq!(parsed[0].qop, vec!["auth"]);
    }

    #[test]
    fn parse_quoted_comma_inside_realm() {
        let parsed = parse_digest_challenges(
            "Digest realm=\"A, B\", nonce=\"n1\", opaque=\"o,p\"",
        );
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].realm, "A, B");
        assert_eq!(parsed[0].nonce, "n1");
        assert_eq!(parsed[0].opaque.as_deref(), Some("o,p"));
    }

    #[test]
    fn parse_digest_without_nonce_is_skipped() {
        assert!(parse_digest_challenges("Digest realm=\"Veyra\"").is_empty());
        // ...but a usable one after it still parses.
        let parsed = parse_digest_challenges(
            "Digest realm=\"Veyra\", Digest realm=\"Veyra\", nonce=\"n2\"",
        );
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].nonce, "n2");
    }

    #[test]
    fn parse_stale_and_qop_auth_int_first() {
        let parsed = parse_digest_challenges(
            "Digest realm=\"Veyra\", nonce=\"n1\", stale=true, qop=\"auth, auth-int\", algorithm=SHA-256",
        );
        assert_eq!(parsed.len(), 1);
        assert!(parsed[0].stale);
        assert_eq!(parsed[0].algorithm, DigestAlgorithm::Sha256);
        assert!(parsed[0].algorithm_specified);
        assert_eq!(parsed[0].qop, vec!["auth", "auth-int"]);
        // qop="auth, auth-int" picks auth.
        let header = digest_auth_header(&parsed[0], "u", "p", "GET", "/", "c").unwrap();
        assert!(header.contains("qop=auth"), "{header}");
    }

    #[test]
    fn parse_unknown_algorithm_is_dropped() {
        assert!(parse_digest_challenges(
            "Digest realm=\"Veyra\", nonce=\"n1\", algorithm=SHA-999"
        )
        .is_empty());
        // Case-insensitive algorithm names parse.
        let parsed = parse_digest_challenges(
            "Digest realm=\"Veyra\", nonce=\"n1\", algorithm=sha-256-sess",
        );
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].algorithm, DigestAlgorithm::Sha256Sess);
    }

    #[test]
    fn parse_two_digest_challenges_stay_in_order() {
        // RFC 7616 §3.7: multiple challenges use different
        // algorithms, most preferred first — order is kept.
        let parsed = parse_digest_challenges(
            "Digest realm=\"Veyra\", nonce=\"n1\", algorithm=SHA-256, \
             Digest realm=\"Veyra\", nonce=\"n2\", algorithm=MD5",
        );
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].algorithm, DigestAlgorithm::Sha256);
        assert_eq!(parsed[0].nonce, "n1");
        assert_eq!(parsed[1].algorithm, DigestAlgorithm::Md5);
        assert_eq!(parsed[1].nonce, "n2");
    }

    #[test]
    fn request_target_paths() {
        let url = |s: &str| veyra_core::parse_url(s).unwrap();
        assert_eq!(request_target(&url("http://h/dir/index.html")), "/dir/index.html");
        assert_eq!(request_target(&url("http://h/a?b=c")), "/a?b=c");
        assert_eq!(request_target(&url("http://h/")), "/");
        assert_eq!(request_target(&url("http://h")), "/");
    }

    #[test]
    fn new_cnonce_is_32_lowercase_hex() {
        let c1 = new_cnonce();
        let c2 = new_cnonce();
        assert_eq!(c1.len(), 32);
        assert!(c1.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        // Random per call (16 fresh bytes — a collision here
        // would be a 2^-128 accident, not a bug in the test).
        assert_ne!(c1, c2);
    }

    #[test]
    fn quoted_values_escape_backslash_and_quote() {
        let mut challenge = challenge_7616(DigestAlgorithm::Md5, false);
        challenge.realm = "a\"b\\c".to_string();
        let header =
            digest_auth_header(&challenge, "u\"x", "p", "GET", "/", "c").unwrap();
        assert!(header.contains("realm=\"a\\\"b\\\\c\""), "{header}");
        assert!(header.contains("username=\"u\\\"x\""), "{header}");
    }
}
