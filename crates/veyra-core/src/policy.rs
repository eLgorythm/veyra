//! M201 H2/H3: iframe sandbox flags + document security
//! policy (CSP / Permissions-Policy / Referrer-Policy).
//! Lives in veyra-core so engine, JS bindings and resource
//! loader can all name it.

use std::collections::HashMap;

use crate::url::parse_url;

/// Parsed `sandbox` attribute tokens. Presence of the
/// attribute (even empty) means sandboxed; each `allow-*`
/// token lifts one restriction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SandboxFlags {
    pub allow_scripts: bool,
    pub allow_same_origin: bool,
    pub allow_forms: bool,
    pub allow_popups: bool,
    pub allow_top_navigation: bool,
    pub allow_modals: bool,
    pub allow_downloads: bool,
}

impl SandboxFlags {
    pub fn parse(attr: &str) -> Self {
        let mut f = SandboxFlags::default();
        for token in attr.split_ascii_whitespace() {
            match token.to_ascii_lowercase().as_str() {
                "allow-scripts" => f.allow_scripts = true,
                "allow-same-origin" => f.allow_same_origin = true,
                "allow-forms" => f.allow_forms = true,
                "allow-popups" => f.allow_popups = true,
                "allow-top-navigation"
                | "allow-top-navigation-by-user-activation"
                | "allow-top-navigation-to-custom-protocols" => {
                    f.allow_top_navigation = true
                }
                "allow-modals" => f.allow_modals = true,
                "allow-downloads" => f.allow_downloads = true,
                _ => {}
            }
        }
        f
    }

    /// Nested sandboxing: child gets the intersection of its
    /// own tokens and the parent frame's flags.
    pub fn intersect(self, parent: SandboxFlags) -> Self {
        SandboxFlags {
            allow_scripts: self.allow_scripts && parent.allow_scripts,
            allow_same_origin: self.allow_same_origin && parent.allow_same_origin,
            allow_forms: self.allow_forms && parent.allow_forms,
            allow_popups: self.allow_popups && parent.allow_popups,
            allow_top_navigation: self.allow_top_navigation
                && parent.allow_top_navigation,
            allow_modals: self.allow_modals && parent.allow_modals,
            allow_downloads: self.allow_downloads && parent.allow_downloads,
        }
    }
}

/// One CSP policy (one header value or one meta element).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CspPolicy {
    pub directives: HashMap<String, Vec<String>>,
}

impl CspPolicy {
    pub fn parse(value: &str) -> Self {
        let mut directives: HashMap<String, Vec<String>> = HashMap::new();
        for part in value.split(';') {
            let mut tokens = part.split_ascii_whitespace();
            let Some(name) = tokens.next() else { continue };
            let name = name.to_ascii_lowercase();
            // First occurrence wins (CSP spec).
            directives
                .entry(name)
                .or_insert_with(|| tokens.map(|t| t.to_string()).collect());
        }
        CspPolicy { directives }
    }

    fn sources(&self, directive: &str) -> Option<&Vec<String>> {
        // Fallback chains (CSP3): script-src-elem -> script-src
        // -> default-src; frame-src -> child-src -> default-src;
        // worker-src -> child-src -> script-src -> default-src.
        let chain: &[&str] = match directive {
            "script-src-elem" | "script-src-attr" => {
                &[directive, "script-src", "default-src"]
            }
            "style-src-elem" | "style-src-attr" => {
                &[directive, "style-src", "default-src"]
            }
            "frame-src" => &["frame-src", "child-src", "default-src"],
            "worker-src" => &["worker-src", "child-src", "script-src", "default-src"],
            "child-src" => &["child-src", "default-src"],
            // CSP3: these never fall back to default-src.
            "form-action" | "base-uri" | "frame-ancestors" => &[directive],
            _ => &[directive, "default-src"],
        };
        for name in chain {
            if let Some(s) = self.directives.get(*name) {
                return Some(s);
            }
        }
        None
    }

    pub fn allows_inline_script(&self, nonce: Option<&str>) -> bool {
        let Some(sources) = self.sources("script-src-elem") else {
            return true;
        };
        if let Some(n) = nonce {
            if !n.is_empty()
                && sources
                    .iter()
                    .any(|s| s.strip_prefix("'nonce-").and_then(|r| r.strip_suffix('\'')) == Some(n))
            {
                return true;
            }
        }
        // 'unsafe-inline' is ignored when a nonce/hash source
        // is present (CSP3).
        let has_nonce_or_hash = sources.iter().any(|s| {
            s.starts_with("'nonce-")
                || s.starts_with("'sha256-")
                || s.starts_with("'sha384-")
                || s.starts_with("'sha512-")
        });
        !has_nonce_or_hash
            && sources.iter().any(|s| s.eq_ignore_ascii_case("'unsafe-inline'"))
    }

    /// M202: inline event-handler attributes
    /// (script-src-attr chain): `'unsafe-inline'` only
    /// (hashes need 'unsafe-hashes', not evaluated).
    pub fn allows_inline_script_attr(&self) -> bool {
        match self.sources("script-src-attr") {
            None => true,
            Some(sources) => sources
                .iter()
                .any(|s| s.eq_ignore_ascii_case("'unsafe-inline'")),
        }
    }

    /// M202: `eval` / `Function` / string timers are governed
    /// by script-src (NOT script-src-elem): allowed only with
    /// `'unsafe-eval'`, or when no script-src/default-src
    /// directive exists at all.
    pub fn allows_eval(&self) -> bool {
        match self.sources("script-src") {
            None => true,
            Some(sources) => sources
                .iter()
                .any(|s| s.eq_ignore_ascii_case("'unsafe-eval'")),
        }
    }

    /// M202: inline `<style>` element (style-src-elem chain):
    /// nonce match, or `'unsafe-inline'` when no nonce/hash
    /// source is present (CSP3, same rule as scripts).
    pub fn allows_inline_style_elem(&self, nonce: Option<&str>) -> bool {
        let Some(sources) = self.sources("style-src-elem") else {
            return true;
        };
        if let Some(n) = nonce {
            if !n.is_empty()
                && sources.iter().any(|s| {
                    s.strip_prefix("'nonce-")
                        .and_then(|r| r.strip_suffix('\''))
                        == Some(n)
                })
            {
                return true;
            }
        }
        let has_nonce_or_hash = sources.iter().any(|s| {
            s.starts_with("'nonce-")
                || s.starts_with("'sha256-")
                || s.starts_with("'sha384-")
                || s.starts_with("'sha512-")
        });
        !has_nonce_or_hash
            && sources
                .iter()
                .any(|s| s.eq_ignore_ascii_case("'unsafe-inline'"))
    }

    /// M202: `style=` attribute (style-src-attr chain).
    /// `'unsafe-hashes'` + hash sources for attributes are not
    /// evaluated (recorded deviation).
    pub fn allows_inline_style_attr(&self) -> bool {
        match self.sources("style-src-attr") {
            None => true,
            Some(sources) => sources
                .iter()
                .any(|s| s.eq_ignore_ascii_case("'unsafe-inline'")),
        }
    }

    pub fn allows_inline_style(&self) -> bool {
        self.allows_inline_style_attr()
    }

    pub fn has_directive(&self, directive: &str) -> bool {
        self.directives.contains_key(directive)
    }

    /// `report-uri` endpoint tokens (may be relative).
    pub fn report_uris(&self) -> Vec<String> {
        self.directives
            .get("report-uri")
            .cloned()
            .unwrap_or_default()
    }

    /// `report-to` group name (first token).
    pub fn report_to_group(&self) -> Option<String> {
        self.directives
            .get("report-to")
            .and_then(|v| v.first().cloned())
    }

    /// URL check for a fetch directive against the document URL.
    pub fn allows_url(&self, directive: &str, doc_url: &str, target_url: &str) -> bool {
        let Some(sources) = self.sources(directive) else {
            return true;
        };
        let Ok(target) = parse_url(target_url) else {
            return false;
        };
        // data:/blob: need explicit scheme source (except where
        // the directive never applies; callers gate).
        for source in sources {
            if source_matches(source, doc_url, &target) {
                return true;
            }
        }
        false
    }

    /// frame-ancestors check: every ancestor origin must match.
    /// No directive = allowed (XFO handled separately).
    pub fn allows_ancestors(&self, doc_url: &str, ancestors: &[String]) -> bool {
        let Some(sources) = self.directives.get("frame-ancestors") else {
            return true;
        };
        ancestors.iter().all(|ancestor| {
            let Ok(parsed) = parse_url(ancestor) else {
                return false;
            };
            sources
                .iter()
                .any(|s| source_matches(s, doc_url, &parsed))
        })
    }
}

fn source_matches(source: &str, doc_url: &str, target: &crate::url::VeyraUrl) -> bool {
    let lower = source.to_ascii_lowercase();
    match lower.as_str() {
        "'none'" | "'unsafe-inline'" | "'unsafe-eval'" | "'strict-dynamic'"
        | "'report-sample'" | "'unsafe-hashes'" => return false,
        "'self'" => {
            return parse_url(doc_url).is_ok_and(|doc| {
                doc.scheme == target.scheme
                    && doc.host.eq_ignore_ascii_case(&target.host)
                    && doc.effective_port() == target.effective_port()
            });
        }
        "*" => {
            return matches!(target.scheme.as_str(), "http" | "https" | "ws" | "wss");
        }
        _ => {}
    }
    if lower.starts_with("'nonce-")
        || lower.starts_with("'sha256-")
        || lower.starts_with("'sha384-")
        || lower.starts_with("'sha512-")
    {
        return false;
    }
    // Scheme source: `https:` / `data:` / `blob:`
    if let Some(scheme) = lower.strip_suffix(':') {
        if !scheme.contains('/') && !scheme.contains('.') {
            return target.scheme.eq_ignore_ascii_case(scheme)
                || (scheme == "http" && target.scheme == "https")
                || (scheme == "ws" && target.scheme == "wss");
        }
    }
    // Host source: [scheme://]host[:port][/path], `*.` wildcard.
    let mut rest = lower.as_str();
    let mut scheme_req: Option<&str> = None;
    if let Some(idx) = rest.find("://") {
        scheme_req = Some(&rest[..idx]);
        rest = &rest[idx + 3..];
    }
    let hostport = rest.split('/').next().unwrap_or(rest);
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => {
            (h, p.parse::<u16>().ok())
        }
        _ => (hostport, None),
    };
    if let Some(scheme) = scheme_req {
        if !(target.scheme.eq_ignore_ascii_case(scheme)
            || (scheme == "http" && target.scheme == "https")
            || (scheme == "ws" && target.scheme == "wss"))
        {
            return false;
        }
    } else if !matches!(target.scheme.as_str(), "http" | "https" | "ws" | "wss") {
        return false;
    }
    let host_ok = if let Some(suffix) = host.strip_prefix("*.") {
        target.host.to_ascii_lowercase().ends_with(&format!(".{suffix}"))
    } else {
        target.host.eq_ignore_ascii_case(host)
    };
    if !host_ok {
        return false;
    }
    match port {
        Some(p) => target.effective_port() == Some(p),
        None => true,
    }
}

/// Per-document security policy bundle.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentPolicy {
    pub csp: Vec<CspPolicy>,
    /// Permissions-Policy feature -> allowlist tokens
    /// (`*`, `self`, origins); empty vec = `()` denied.
    pub permissions: HashMap<String, Vec<String>>,
    pub referrer_policy: Option<String>,
    pub x_frame_options: Option<String>,
    /// M202: `Reporting-Endpoints` header: group -> URL
    /// (for CSP `report-to`).
    pub reporting_endpoints: HashMap<String, String>,
}

/// Permissions-Policy features Veyra knows how to delegate
/// into iframes. Only clipboard-* has a live API today; the
/// rest are plumbed so a future API inherits the gate, and
/// their absence is recorded, not faked.
pub const PERMISSION_FEATURES: &[&str] = &[
    "clipboard-read",
    "clipboard-write",
    "geolocation",
    "camera",
    "microphone",
    "notifications",
    "fullscreen",
    "payment",
    "autoplay",
    "display-capture",
    "publickey-credentials-get",
    "screen-wake-lock",
    "usb",
    "serial",
    "bluetooth",
    "midi",
    "gyroscope",
    "accelerometer",
    "magnetometer",
    "ambient-light-sensor",
    "encrypted-media",
    "picture-in-picture",
    "xr-spatial-tracking",
    "gamepad",
    "hid",
    "idle-detection",
    "local-fonts",
    "window-management",
];

impl DocumentPolicy {
    pub fn from_headers(headers: &[(String, String)]) -> Self {
        let mut policy = DocumentPolicy::default();
        for (name, value) in headers {
            match name.to_ascii_lowercase().as_str() {
                "content-security-policy" => policy.csp.push(CspPolicy::parse(value)),
                "permissions-policy" => {
                    for part in value.split(',') {
                        let part = part.trim();
                        if let Some((feature, list)) = part.split_once('=') {
                            let list = list.trim().trim_start_matches('(').trim_end_matches(')');
                            policy.permissions.insert(
                                feature.trim().to_ascii_lowercase(),
                                list.split_ascii_whitespace()
                                    .map(|t| t.trim_matches('"').to_string())
                                    .collect(),
                            );
                        }
                    }
                }
                "referrer-policy" => {
                    // Last recognized token wins.
                    for token in value.split(',') {
                        let token = token.trim().to_ascii_lowercase();
                        if is_referrer_policy(&token) {
                            policy.referrer_policy = Some(token);
                        }
                    }
                }
                "x-frame-options" => {
                    policy.x_frame_options = Some(value.trim().to_ascii_uppercase());
                }
                "reporting-endpoints" => {
                    // `group="https://…", other="https://…"`
                    for part in value.split(',') {
                        if let Some((group, url)) = part.trim().split_once('=') {
                            policy.reporting_endpoints.insert(
                                group.trim().to_ascii_lowercase(),
                                url.trim().trim_matches('"').to_string(),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        policy
    }

    pub fn merge_meta_csp(&mut self, value: &str) {
        self.csp.push(CspPolicy::parse(value));
    }

    pub fn allows_inline_script(&self, nonce: Option<&str>) -> bool {
        self.csp.iter().all(|p| p.allows_inline_script(nonce))
    }

    pub fn allows_inline_style(&self) -> bool {
        self.csp.iter().all(|p| p.allows_inline_style())
    }

    pub fn allows_eval(&self) -> bool {
        self.csp.iter().all(|p| p.allows_eval())
    }

    pub fn allows_inline_script_attr(&self) -> bool {
        self.csp.iter().all(|p| p.allows_inline_script_attr())
    }

    pub fn allows_inline_style_elem(&self, nonce: Option<&str>) -> bool {
        self.csp
            .iter()
            .all(|p| p.allows_inline_style_elem(nonce))
    }

    pub fn allows_inline_style_attr(&self) -> bool {
        self.csp.iter().all(|p| p.allows_inline_style_attr())
    }

    pub fn upgrade_insecure_requests(&self) -> bool {
        self.csp
            .iter()
            .any(|p| p.has_directive("upgrade-insecure-requests"))
    }

    pub fn block_all_mixed_content(&self) -> bool {
        self.csp
            .iter()
            .any(|p| p.has_directive("block-all-mixed-content"))
    }

    /// All CSP violation report endpoints: `report-uri`
    /// tokens plus `report-to` groups resolved through the
    /// `Reporting-Endpoints` header. `(url, is_report_to)`.
    pub fn report_endpoints(&self) -> Vec<(String, bool)> {
        let mut out: Vec<(String, bool)> = Vec::new();
        for csp in &self.csp {
            for uri in csp.report_uris() {
                out.push((uri, false));
            }
            if let Some(group) = csp.report_to_group() {
                if let Some(url) = self
                    .reporting_endpoints
                    .get(&group.to_ascii_lowercase())
                {
                    out.push((url.clone(), true));
                }
            }
        }
        out
    }

    pub fn allows_url(&self, directive: &str, doc_url: &str, target_url: &str) -> bool {
        self.csp
            .iter()
            .all(|p| p.allows_url(directive, doc_url, target_url))
    }

    /// Whether this document may be framed by `ancestors`
    /// (parent chain URLs, nearest first). XFO DENY /
    /// SAMEORIGIN + CSP frame-ancestors.
    pub fn allows_framing(&self, doc_url: &str, ancestors: &[String]) -> bool {
        if let Some(xfo) = &self.x_frame_options {
            if xfo == "DENY" {
                return false;
            }
            if xfo == "SAMEORIGIN" {
                let doc = parse_url(doc_url).ok();
                let same = ancestors.iter().all(|a| {
                    parse_url(a).is_ok_and(|p| {
                        doc.as_ref().is_some_and(|d| {
                            d.scheme == p.scheme
                                && d.host.eq_ignore_ascii_case(&p.host)
                                && d.effective_port() == p.effective_port()
                        })
                    })
                });
                if !same {
                    return false;
                }
            }
        }
        self.csp
            .iter()
            .all(|p| p.allows_ancestors(doc_url, ancestors))
    }

    /// Permissions-Policy gate for `feature` in this document.
    /// Absent feature = allowed (default allowlist `self` for
    /// the features Veyra exposes).
    pub fn allows_permission(&self, feature: &str, doc_url: &str) -> bool {
        let origin = parse_url(doc_url)
            .map(|d| d.serialize_origin())
            .unwrap_or_default();
        self.allows_permission_origin(feature, doc_url, &origin)
    }

    /// Gate for `feature` used by `origin` under this policy,
    /// whose `self` is `self_url`'s origin. Absent feature =
    /// default allowlist `self`: only the self origin passes.
    /// (M201 treated absent as allow-all, which was correct
    /// for the top document checking itself but would have
    /// delegated everything cross-origin.)
    pub fn allows_permission_origin(
        &self,
        feature: &str,
        self_url: &str,
        origin: &str,
    ) -> bool {
        let self_origin = parse_url(self_url)
            .map(|d| d.serialize_origin())
            .unwrap_or_default();
        let Some(list) = self.permissions.get(feature) else {
            return origin == self_origin;
        };
        list.iter().any(|token| {
            token == "*"
                || (token == "self" && origin == self_origin)
                || token == origin
        })
    }

    /// M202: fold parent Permissions-Policy + the iframe
    /// `allow` attribute into this (frame) policy. For every
    /// known feature the effective decision for the frame
    /// origin is computed and stored explicitly (origin token
    /// = allowed, empty = denied), intersected with the frame
    /// document's own header policy. `allow` syntax:
    /// `feature; feature2 'src'; feature3 *; feature4 'none';
    /// feature5 https://origin` — a bare feature means `'src'`
    /// (the frame's origin). An unlisted feature keeps the
    /// default (`self` of the parent), so a cross-origin frame
    /// gets nothing unlisted. `allowfullscreen` is handled by
    /// the caller appending `fullscreen` to the allow value.
    pub fn apply_iframe_delegation(
        &mut self,
        parent: &DocumentPolicy,
        allow_attr: Option<&str>,
        parent_url: &str,
        frame_url: &str,
    ) {
        let frame_origin = parse_url(frame_url)
            .map(|d| d.serialize_origin())
            .unwrap_or_default();
        // Parse the allow attribute into feature -> tokens.
        let mut allow_map: HashMap<String, Vec<String>> = HashMap::new();
        if let Some(allow) = allow_attr {
            for part in allow.split(';') {
                let mut tokens = part.split_ascii_whitespace();
                let Some(feature) = tokens.next() else { continue };
                let feature = feature.to_ascii_lowercase();
                let rest: Vec<String> = tokens
                    .map(|t| t.trim_matches(|c| c == '\'' || c == '"').to_string())
                    .collect();
                allow_map.insert(
                    feature,
                    if rest.is_empty() {
                        vec!["src".to_string()]
                    } else {
                        rest
                    },
                );
            }
        }
        for feature in PERMISSION_FEATURES {
            // Parent header policy must allow the frame origin.
            let parent_ok =
                parent.allows_permission_origin(feature, parent_url, &frame_origin);
            // The allow attribute: listed -> its tokens decide;
            // unlisted -> default self (parent origin only).
            let allow_ok = match allow_map.get(*feature) {
                Some(tokens) => tokens.iter().any(|t| {
                    t == "*"
                        || t == "src"
                        || (t == "self"
                            && frame_origin
                                == parse_url(parent_url)
                                    .map(|d| d.serialize_origin())
                                    .unwrap_or_default())
                        || *t == frame_origin
                }),
                None => {
                    frame_origin
                        == parse_url(parent_url)
                            .map(|d| d.serialize_origin())
                            .unwrap_or_default()
                }
            };
            // The frame's own header policy (self = frame).
            let own_ok =
                self.allows_permission_origin(feature, frame_url, &frame_origin);
            let allowed = parent_ok && allow_ok && own_ok;
            self.permissions.insert(
                feature.to_string(),
                if allowed {
                    vec![frame_origin.clone()]
                } else {
                    Vec::new()
                },
            );
        }
    }
}

/// M202: upgrade an insecure URL for
/// `upgrade-insecure-requests` / HSTS: http->https,
/// ws->wss, default insecure port dropped. `None` when the
/// URL is not http/ws.
pub fn upgraded_url(url: &str) -> Option<String> {
    let mut parsed = parse_url(url).ok()?;
    match parsed.scheme.as_str() {
        "http" => {
            parsed.scheme = "https".to_string();
            if parsed.port == Some(80) {
                parsed.port = None;
            }
        }
        "ws" => {
            parsed.scheme = "wss".to_string();
            if parsed.port == Some(80) {
                parsed.port = None;
            }
        }
        _ => return None,
    }
    Some(parsed.to_href())
}

pub fn is_referrer_policy(token: &str) -> bool {
    matches!(
        token,
        "no-referrer"
            | "no-referrer-when-downgrade"
            | "origin"
            | "origin-when-cross-origin"
            | "same-origin"
            | "strict-origin"
            | "strict-origin-when-cross-origin"
            | "unsafe-url"
    )
}

/// Compute the `Referer` header value for a request from
/// `initiator_url` to `target_url` under `policy`
/// (default strict-origin-when-cross-origin).
pub fn referer_for(
    policy: Option<&str>,
    initiator_url: &str,
    target_url: &str,
) -> Option<String> {
    let initiator = parse_url(initiator_url).ok()?;
    if !matches!(initiator.scheme.as_str(), "http" | "https") {
        return None;
    }
    let target = parse_url(target_url).ok()?;
    let same_origin = initiator.scheme == target.scheme
        && initiator.host.eq_ignore_ascii_case(&target.host)
        && initiator.effective_port() == target.effective_port();
    let downgrade = initiator.scheme == "https" && target.scheme == "http";
    let full = initiator.to_display();
    let origin = format!("{}/", initiator.serialize_origin());
    match policy.unwrap_or("strict-origin-when-cross-origin") {
        "no-referrer" => None,
        "no-referrer-when-downgrade" => {
            if downgrade { None } else { Some(full) }
        }
        "origin" => Some(origin),
        "origin-when-cross-origin" => {
            if same_origin { Some(full) } else { Some(origin) }
        }
        "same-origin" => {
            if same_origin { Some(full) } else { None }
        }
        "strict-origin" => {
            if downgrade { None } else { Some(origin) }
        }
        "unsafe-url" => Some(full),
        // strict-origin-when-cross-origin (default)
        _ => {
            if same_origin {
                Some(full)
            } else if downgrade {
                None
            } else {
                Some(origin)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_parse_and_intersect() {
        let f = SandboxFlags::parse("allow-scripts allow-same-origin bogus");
        assert!(f.allow_scripts && f.allow_same_origin && !f.allow_forms);
        let parent = SandboxFlags::parse("allow-scripts");
        let child = f.intersect(parent);
        assert!(child.allow_scripts && !child.allow_same_origin);
    }

    #[test]
    fn csp_script_src() {
        let p = DocumentPolicy::from_headers(&[(
            "Content-Security-Policy".into(),
            "script-src 'self' https://cdn.example.com".into(),
        )]);
        assert!(!p.allows_inline_script(None));
        assert!(p.allows_url("script-src", "https://a.test/", "https://a.test/x.js"));
        assert!(p.allows_url("script-src", "https://a.test/", "https://cdn.example.com/x.js"));
        assert!(!p.allows_url("script-src", "https://a.test/", "https://evil.test/x.js"));
        let none = DocumentPolicy::from_headers(&[(
            "content-security-policy".into(),
            "default-src 'none'".into(),
        )]);
        assert!(!none.allows_url("img-src", "https://a.test/", "https://a.test/i.png"));
        assert!(!none.allows_inline_script(None));
    }

    #[test]
    fn xfo_and_frame_ancestors() {
        let deny = DocumentPolicy::from_headers(&[(
            "x-frame-options".into(),
            "DENY".into(),
        )]);
        assert!(!deny.allows_framing("https://a.test/", &["https://a.test/".into()]));
        let fa = DocumentPolicy::from_headers(&[(
            "content-security-policy".into(),
            "frame-ancestors 'self'".into(),
        )]);
        assert!(fa.allows_framing("https://a.test/", &["https://a.test/".into()]));
        assert!(!fa.allows_framing("https://a.test/", &["https://b.test/".into()]));
    }

    fn csp(value: &str) -> DocumentPolicy {
        DocumentPolicy::from_headers(&[(
            "content-security-policy".into(),
            value.into(),
        )])
    }

    #[test]
    fn m202_eval_and_style_and_fallbacks() {
        // eval: script-src without unsafe-eval blocks; with it
        // allows; script-src-elem alone does not govern eval.
        assert!(!csp("script-src 'self'").allows_eval());
        assert!(csp("script-src 'self' 'unsafe-eval'").allows_eval());
        assert!(csp("script-src-elem 'self'").allows_eval());
        assert!(!csp("default-src 'self'").allows_eval());
        assert!(csp("img-src 'self'").allows_eval());
        // style elem/attr chains + nonce.
        let p = csp("style-src 'self'");
        assert!(!p.allows_inline_style_elem(None));
        assert!(!p.allows_inline_style_attr());
        let p = csp("style-src 'unsafe-inline' 'nonce-abc'");
        assert!(p.allows_inline_style_elem(Some("abc")));
        assert!(!p.allows_inline_style_elem(None)); // nonce kills unsafe-inline
        assert!(p.allows_inline_style_attr());
        let p = csp("style-src-attr 'unsafe-inline'; style-src 'self'");
        assert!(p.allows_inline_style_attr());
        assert!(!p.allows_inline_style_elem(None));
        // form-action / base-uri: no default-src fallback.
        let p = csp("default-src 'none'");
        assert!(p.allows_url("form-action", "https://a.test/", "https://b.test/x"));
        assert!(p.allows_url("base-uri", "https://a.test/", "https://b.test/"));
        assert!(!p.allows_url("font-src", "https://a.test/", "https://a.test/f.woff"));
        assert!(!p.allows_url("media-src", "https://a.test/", "https://a.test/v.mp4"));
        assert!(!p.allows_url("object-src", "https://a.test/", "https://a.test/o.swf"));
        let p = csp("form-action 'self'; base-uri 'none'; object-src 'none'");
        assert!(p.allows_url("form-action", "https://a.test/", "https://a.test/go"));
        assert!(!p.allows_url("form-action", "https://a.test/", "https://b.test/go"));
        assert!(!p.allows_url("base-uri", "https://a.test/", "https://a.test/"));
        // UIR / BAMC / report endpoints.
        let p = DocumentPolicy::from_headers(&[
            (
                "content-security-policy".into(),
                "upgrade-insecure-requests; block-all-mixed-content; report-uri /r; report-to grp".into(),
            ),
            (
                "reporting-endpoints".into(),
                "grp=\"https://a.test/reports\"".into(),
            ),
        ]);
        assert!(p.upgrade_insecure_requests() && p.block_all_mixed_content());
        assert_eq!(
            p.report_endpoints(),
            vec![
                ("/r".to_string(), false),
                ("https://a.test/reports".to_string(), true)
            ]
        );
        assert_eq!(
            upgraded_url("http://a.test:80/x?y#z").as_deref(),
            Some("https://a.test/x?y#z")
        );
        assert_eq!(upgraded_url("ws://a.test/s").as_deref(), Some("wss://a.test/s"));
        assert_eq!(upgraded_url("https://a.test/"), None);
    }

    #[test]
    fn m202_permissions_delegation() {
        // Parent denies clipboard-write for everyone; allow
        // attr cannot resurrect it.
        let parent = DocumentPolicy::from_headers(&[(
            "permissions-policy".into(),
            "clipboard-write=(), geolocation=(self \"https://kid.test\")".into(),
        )]);
        let mut frame = DocumentPolicy::default();
        frame.apply_iframe_delegation(
            &parent,
            Some("clipboard-write; geolocation; camera"),
            "https://a.test/",
            "https://kid.test/",
        );
        assert!(!frame.allows_permission("clipboard-write", "https://kid.test/"));
        assert!(frame.allows_permission("geolocation", "https://kid.test/"));
        // camera: parent default self + allow listed, but the
        // parent policy default does not include kid origin.
        assert!(!frame.allows_permission("camera", "https://kid.test/"));
        // Same-origin frame, no allow attr: default self passes.
        let mut same = DocumentPolicy::default();
        same.apply_iframe_delegation(
            &DocumentPolicy::default(),
            None,
            "https://a.test/",
            "https://a.test/frame",
        );
        assert!(same.allows_permission("camera", "https://a.test/frame"));
        // Cross-origin, no allow: denied.
        let mut cross = DocumentPolicy::default();
        cross.apply_iframe_delegation(
            &DocumentPolicy::default(),
            None,
            "https://a.test/",
            "https://kid.test/",
        );
        assert!(!cross.allows_permission("camera", "https://kid.test/"));
        // allow="camera *" + parent allows all.
        let parent_all = DocumentPolicy::from_headers(&[(
            "permissions-policy".into(),
            "camera=*".into(),
        )]);
        let mut f2 = DocumentPolicy::default();
        f2.apply_iframe_delegation(
            &parent_all,
            Some("camera"),
            "https://a.test/",
            "https://kid.test/",
        );
        assert!(f2.allows_permission("camera", "https://kid.test/"));
    }

    #[test]
    fn referer_policies() {
        assert_eq!(
            referer_for(None, "https://a.test/page?x=1", "https://b.test/"),
            Some("https://a.test/".to_string())
        );
        assert_eq!(
            referer_for(None, "https://a.test/page", "http://b.test/"),
            None
        );
        assert_eq!(
            referer_for(Some("no-referrer"), "https://a.test/", "https://a.test/x"),
            None
        );
        assert_eq!(
            referer_for(Some("unsafe-url"), "https://a.test/p?q=1", "https://b.test/"),
            Some("https://a.test/p?q=1".to_string())
        );
    }
}

/// M201 H12: unpredictable token (128-bit, hex) from the OS
/// RNG. Fallback mixes time/pid/counter — only if /dev/urandom
/// is unavailable (never on Linux).
pub fn random_token() -> String {
    use std::io::Read;
    let mut bytes = [0u8; 16];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .is_ok()
    {
        return bytes.iter().map(|b| format!("{b:02x}")).collect();
    }
    static COUNTER: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:016x}{:016x}", now as u64 ^ (std::process::id() as u64) << 32, n)
}

/// M202 H12: unpredictable numeric id from the OS RNG (the
/// low `bits` of a random u64, forced non-zero when `bits`
/// allows). Used to seed/allocate target/tab/frame/worker/
/// context ids so automation-visible ids are not guessable
/// sequences. Fallback mirrors `random_token`.
pub fn random_u64() -> u64 {
    use std::io::Read;
    let mut bytes = [0u8; 8];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .is_ok()
    {
        return u64::from_le_bytes(bytes);
    }
    static COUNTER: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0x9e37_79b9_7f4a_7c15);
    let n = COUNTER.fetch_add(0x9e37_79b9_7f4a_7c15, std::sync::atomic::Ordering::Relaxed);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    now ^ n ^ (std::process::id() as u64) << 32
}

/// M201 H12: loopback Host/Origin validation for automation
/// servers. Host must be loopback (DNS-rebinding defense);
/// Origin, when present, must be loopback (browser-page
/// drive-by defense). Absent Origin is allowed: Node
/// Playwright/Puppeteer clients send none.
pub fn loopback_headers_ok(headers: &[(String, String)]) -> bool {
    let get = |name: &str| {
        headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim().to_string())
    };
    let host_ok = match get("host") {
        Some(host) => is_loopback_authority(&host),
        None => false,
    };
    if !host_ok {
        return false;
    }
    match get("origin") {
        None => true,
        Some(origin) => {
            let authority = origin
                .split("://")
                .nth(1)
                .unwrap_or("")
                .split('/')
                .next()
                .unwrap_or("");
            is_loopback_authority(authority)
        }
    }
}

fn is_loopback_authority(authority: &str) -> bool {
    let authority = authority.trim();
    let host = if let Some(rest) = authority.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}
