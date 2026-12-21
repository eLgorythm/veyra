//! Redirect policy (pure function, unit-testable).
//!
//! - Relative `Location` values resolve against the current URL via
//!   `VeyraUrl::resolve`.
//! - Only `http`/`https` targets are followed; anything else is
//!   `NetError::UnsupportedScheme`.
//! - An `https` → `http` downgrade is refused (`RedirectDowngrade`):
//!   fail closed, never silently drop to plaintext.
//! - `redirects_so_far >= max` is `TooManyRedirects`.
//! - 301/302/303/307/308 are all followed; 303 "becomes GET" is
//!   trivially satisfied because this client only ever issues GET.

use veyra_core::{parse_url, VeyraUrl};

use crate::client::NetError;

/// Resolve one redirect step. `current` is the URL that was just
/// fetched; `location` is the raw `Location` header value.
pub fn resolve_redirect(
    current: &VeyraUrl,
    location: &str,
    redirects_so_far: usize,
    max: usize,
) -> Result<VeyraUrl, NetError> {
    if redirects_so_far >= max {
        return Err(NetError::TooManyRedirects);
    }
    let target = current
        .resolve(location)
        .map_err(|e| NetError::InvalidUrl(e.to_string()))?;
    match target.scheme.as_str() {
        "http" | "https" => {}
        other => return Err(NetError::UnsupportedScheme(other.to_string())),
    }
    if current.scheme == "https" && target.scheme == "http" {
        return Err(NetError::RedirectDowngrade {
            from: current.to_display(),
            to: target.to_display(),
        });
    }
    Ok(target)
}

/// True when `status` is a redirect status this client follows and
/// `location` is present.
pub fn is_redirect(status: u16, location: Option<&str>) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308) && location.is_some()
}

/// M144 item 3: whether the RAW `Location` string includes
/// credentials — Fetch §4.5 steps 9–10 ("`locationURL` includes
/// credentials") + URL Standard "includes credentials" (a URL
/// includes credentials if its username or password is not the
/// empty string). Runs on the raw string BEFORE `VeyraUrl::resolve`
/// strips userinfo: the authority is the part after `://` (or
/// after a leading `//` for a scheme-relative URL) up to the next
/// `/` (or the end); the userinfo is the part before the LAST `@`
/// in the authority; it counts iff the username (before the first
/// `:`) or the password (after it) is non-empty. A relative
/// `Location` has no authority and never counts.
pub fn location_includes_credentials(raw: &str) -> bool {
    let after_scheme = match raw.find("://") {
        Some(i) => &raw[i + 3..],
        None => raw.strip_prefix("//").unwrap_or(raw),
    };
    let authority = after_scheme.split('/').next().unwrap_or("");
    let Some(at) = authority.rfind('@') else {
        return false;
    };
    let userinfo = &authority[..at];
    match userinfo.split_once(':') {
        Some((user, pass)) => !user.is_empty() || !pass.is_empty(),
        None => !userinfo.is_empty(),
    }
}

/// Parse an absolute URL string (used by the client entry point).
pub fn parse_http_url(url: &str) -> Result<VeyraUrl, NetError> {
    let parsed = parse_url(url).map_err(|e| NetError::InvalidUrl(e.to_string()))?;
    match parsed.scheme.as_str() {
        "http" | "https" => Ok(parsed),
        other => Err(NetError::UnsupportedScheme(other.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_core::parse_url;

    fn url(s: &str) -> VeyraUrl {
        parse_url(s).unwrap()
    }

    #[test]
    fn relative_and_absolute_redirects() {
        let current = url("https://example.com/a/b");
        assert_eq!(
            resolve_redirect(&current, "/c", 0, 5).unwrap().to_display(),
            "https://example.com/c"
        );
        assert_eq!(
            resolve_redirect(&current, "c", 0, 5).unwrap().to_display(),
            "https://example.com/a/c"
        );
        assert_eq!(
            resolve_redirect(&current, "https://other.test/x", 0, 5)
                .unwrap()
                .to_display(),
            "https://other.test/x"
        );
        // Scheme-relative keeps https.
        assert_eq!(
            resolve_redirect(&current, "//other.test/x", 0, 5)
                .unwrap()
                .to_display(),
            "https://other.test/x"
        );
    }

    #[test]
    fn downgrade_is_refused() {
        let current = url("https://example.com/a");
        let err = resolve_redirect(&current, "http://example.com/b", 0, 5).unwrap_err();
        assert_eq!(
            err,
            NetError::RedirectDowngrade {
                from: "https://example.com/a".to_string(),
                to: "http://example.com/b".to_string(),
            }
        );
        // http -> https upgrade is fine.
        let plain = url("http://example.com/a");
        assert_eq!(
            resolve_redirect(&plain, "https://example.com/b", 0, 5)
                .unwrap()
                .to_display(),
            "https://example.com/b"
        );
    }

    #[test]
    fn loop_cap_and_non_http_scheme() {
        let current = url("https://example.com/a");
        assert_eq!(
            resolve_redirect(&current, "/b", 5, 5).unwrap_err(),
            NetError::TooManyRedirects
        );
        assert_eq!(
            resolve_redirect(&current, "/b", 4, 5).unwrap().to_display(),
            "https://example.com/b"
        );
        assert_eq!(
            resolve_redirect(&current, "ftp://example.com/x", 0, 5).unwrap_err(),
            NetError::UnsupportedScheme("ftp".to_string())
        );
        assert_eq!(
            resolve_redirect(&current, "javascript:alert(1)", 0, 5).unwrap_err(),
            NetError::UnsupportedScheme("javascript".to_string())
        );
    }

    #[test]
    fn redirect_status_detection() {
        assert!(is_redirect(301, Some("/x")));
        assert!(is_redirect(308, Some("/x")));
        assert!(!is_redirect(301, None));
        assert!(!is_redirect(200, Some("/x")));
        assert!(!is_redirect(404, Some("/x")));
    }

    #[test]
    fn location_includes_credentials_cases() {
        // M144 item 3: URL Standard "includes credentials" —
        // username or password non-empty.
        assert!(location_includes_credentials(
            "http://user:pass@host.example/x"
        ));
        assert!(location_includes_credentials("http://user@host.example/x"));
        assert!(location_includes_credentials(
            "http://:pass@host.example/x"
        ));
        assert!(location_includes_credentials("http://user:pass@host.example"));
        // Scheme-relative counts too (the authority is still there).
        assert!(location_includes_credentials("//user@host.example/x"));
        // Empty userinfo does NOT count (username AND password empty).
        assert!(!location_includes_credentials("http://:@host.example/x"));
        // No userinfo at all.
        assert!(!location_includes_credentials("http://host.example/x"));
        assert!(!location_includes_credentials("//host.example/x"));
        // Relative locations have no authority.
        assert!(!location_includes_credentials("/relative"));
        assert!(!location_includes_credentials("relative/path"));
        // An `@` in the PATH is not userinfo.
        assert!(!location_includes_credentials("http://host.example/a@b"));
    }

    #[test]
    fn redirect_fragment_handling_m100() {
        // M100: `resolve` carries fragments, so a redirect
        // `Location` WITH a fragment sets it on the target;
        // a fragment-free `Location` clears the request's
        // fragment at this layer (the engine re-attaches the
        // requested fragment when minting the document URL).
        let current = url("https://example.com/a/b#req");
        let target = resolve_redirect(&current, "/c#frag", 0, 5).unwrap();
        assert_eq!(target.fragment.as_deref(), Some("frag"));
        assert_eq!(target.to_href(), "https://example.com/c#frag");
        assert_eq!(target.to_display(), "https://example.com/c");
        let cleared = resolve_redirect(&current, "/c", 0, 5).unwrap();
        assert_eq!(cleared.fragment, None);
        // Absolute redirect with a fragment.
        let abs = resolve_redirect(&current, "https://other.test/x#y", 0, 5).unwrap();
        assert_eq!(abs.to_href(), "https://other.test/x#y");
    }
}
