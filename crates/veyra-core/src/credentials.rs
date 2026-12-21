//! M140: the credentials mode for one fetch — the channel from
//! `fetch()`'s `init.credentials` (and XHR's `withCredentials`)
//! to the client's cookie attach.
//!
//! The enum lives HERE, not in `veyra-net`, because the
//! `FetchHook` seam in `veyra-js` is UNGATED (the stub build
//! compiles it) while `veyra-net` is an optional dependency of
//! `veyra-js` (feature `js` only). `veyra-core` is a
//! non-optional dependency of both crates, so the mode type can
//! be named from the ungated hook. `veyra-net` owns the
//! enforcement (`FetchCredentials`, `cookies_allowed` in
//! `client.rs`) and re-exports this enum.

/// The credentials mode for one fetch (Fetch §4.6 step 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CredentialsMode {
    /// Never attach cookies (fetch `credentials: 'omit'`;
    /// CORS preflights always).
    Omit,
    /// Attach only while the fetch is untainted (fetch
    /// `credentials: 'same-origin'`, the default; XHR with
    /// `withCredentials` false).
    SameOrigin,
    /// Always attach (fetch `credentials: 'include'`; XHR with
    /// `withCredentials` true).
    Include,
}

/// M142: the CORS settings attribute credentials mode for a module
/// script's `crossorigin` attribute (HTML §2.5.4 + §4.12.1.1 step 27,
/// live-verified §2.1 of the M142 eval): the attribute is an enumerated
/// attribute — missing value default is No CORS, invalid/empty value
/// default is Anonymous. For module scripts (mode always `cors`) the
/// translation is: absent → `same-origin`; `anonymous` (including
/// empty/invalid values) → `same-origin`; `use-credentials` →
/// `include`. There is NO way to get `omit` through the attribute —
/// the 2018 spec change (whatwg/html PR #3656) moved the module
/// default from `omit` to `same-origin`. The comparison is ASCII
/// case-insensitive (enumerated attribute keywords). Lives here (not
/// in `veyra-js`) because `veyra-resource`'s `collect_resources`
/// needs it too and must not depend on `veyra-js`.
pub fn credentials_mode_from_crossorigin(attr: Option<&str>) -> CredentialsMode {
    match attr {
        Some(v) if v.eq_ignore_ascii_case("use-credentials") => CredentialsMode::Include,
        _ => CredentialsMode::SameOrigin,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossorigin_attribute_maps_to_mode() {
        // Absent, anonymous, empty, invalid — all same-origin.
        assert_eq!(
            credentials_mode_from_crossorigin(None),
            CredentialsMode::SameOrigin
        );
        assert_eq!(
            credentials_mode_from_crossorigin(Some("anonymous")),
            CredentialsMode::SameOrigin
        );
        assert_eq!(
            credentials_mode_from_crossorigin(Some("")),
            CredentialsMode::SameOrigin
        );
        assert_eq!(
            credentials_mode_from_crossorigin(Some("bogus")),
            CredentialsMode::SameOrigin
        );
        // use-credentials — ASCII case-insensitive (enumerated).
        assert_eq!(
            credentials_mode_from_crossorigin(Some("use-credentials")),
            CredentialsMode::Include
        );
        assert_eq!(
            credentials_mode_from_crossorigin(Some("USE-CREDENTIALS")),
            CredentialsMode::Include
        );
        assert_eq!(
            credentials_mode_from_crossorigin(Some("Use-Credentials")),
            CredentialsMode::Include
        );
    }
}
