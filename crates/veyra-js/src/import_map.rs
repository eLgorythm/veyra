//! Import maps — Tier 1: top-level `"imports"` (M136) + Tier 2:
//! `"scopes"` (M173).
//!
//! WHATWG HTML Standard import maps: an inline
//! `<script type="importmap">` JSON document maps bare specifiers
//! to URLs. Both `"imports"` and `"scopes"` are optional members
//! (a scopes-only map is valid). Scope keys are URLs, resolved
//! against the map's base URL (the document URL for inline maps)
//! AT PARSE TIME, like mapped values; an invalid scope key skips
//! that whole scope entry, a non-object scope value skips that
//! scope entry — per-entry validation, never fail the whole map.
//! The map is consulted by `resolve_specifier` (`loader.rs`, the
//! M135 seam) for bare specifiers only — relative, root-relative,
//! and absolute-URL specifiers bypass it. Lookup is
//! referrer-aware: the most-specific matching scope wins, then
//! top-level `"imports"`; a `null` entry that matches throws
//! immediately with NO fallback.
//!
//! Mapped values are resolved to absolute `http(s)` URLs against
//! the map's base URL (the document URL for inline maps) AT PARSE
// TIME, so lookup is a pure string operation and the map carries
//! no base URL around. Invalid entries are skipped individually
//! (never fail the whole map); an invalid document (bad JSON,
//! `"imports"` present but not an object, `"scopes"` present but
//! not an object, or neither member present) fails the whole
//! parse and the caller ignores the map.

use veyra_core::parse_url;

/// One parsed mapping value: an absolute URL, or `Blocked` for a
/// JSON `null` value (the specifier resolves to a `TypeError`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportMapValue {
    Url(String),
    Blocked,
}

/// A parsed import map: `(key, value)` entries in document order.
/// Prefix keys end in `/`; exact keys do not. `scopes` holds
/// `(scope-prefix URL, scope entries)` pairs, sorted most-specific
/// first (longest prefix) at parse time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportMap {
    entries: Vec<(String, ImportMapValue)>,
    scopes: Vec<(String, Vec<(String, ImportMapValue)>)>,
}

impl ImportMap {
    /// Parse an import-map JSON document against `base_url` (the
    /// document URL for inline maps). `Err` only when the whole
    /// document is unusable — bad JSON, `"imports"` present but
    /// not an object, `"scopes"` present but not an object, or
    /// neither member present. Bad ENTRIES are skipped, never an
    /// `Err`. Both members are optional (M173): a scopes-only
    /// map is valid.
    pub fn parse(json: &str, base_url: &str) -> Result<Self, String> {
        let value: serde_json::Value =
            serde_json::from_str(json).map_err(|e| format!("import map is not valid JSON: {e}"))?;
        let imports = match value.get("imports") {
            None => None,
            Some(v) => Some(
                v.as_object()
                    .ok_or_else(|| "import map \"imports\" is not an object".to_string())?,
            ),
        };
        let scopes = match value.get("scopes") {
            None => None,
            Some(v) => Some(
                v.as_object()
                    .ok_or_else(|| "import map \"scopes\" is not an object".to_string())?,
            ),
        };
        if imports.is_none() && scopes.is_none() {
            return Err(
                "import map has neither \"imports\" nor \"scopes\"".to_string(),
            );
        }
        let base = parse_url(base_url).ok();
        let mut entries = Vec::new();
        if let Some(imports) = imports {
            for (key, raw) in imports {
                if let Some(entry) = parse_entry(key, raw, base.as_ref()) {
                    entries.push(entry);
                }
            }
        }
        let mut scopes_out: Vec<(String, Vec<(String, ImportMapValue)>)> = Vec::new();
        if let Some(scopes) = scopes {
            for (key, raw) in scopes {
                // A non-object scope value skips that scope entry.
                let Some(scope_map) = raw.as_object() else {
                    continue;
                };
                // An invalid scope key (unresolvable URL) skips
                // that whole scope entry.
                let Some(prefix) = resolve_scope_prefix(key, base.as_ref()) else {
                    continue;
                };
                let mut scope_entries = Vec::new();
                for (key, raw) in scope_map {
                    if let Some(entry) = parse_entry(key, raw, base.as_ref()) {
                        scope_entries.push(entry);
                    }
                }
                scopes_out.push((prefix, scope_entries));
            }
        }
        // Most-specific first: longest prefix wins. Sorting by
        // length descending is the spec's code-unit ordering for
        // this case — two scope prefixes can both match one
        // referrer only when one is a prefix of the other, and
        // then the longer one is strictly more specific (spec
        // §8.1.5.2). Stable: document order breaks ties between
        // equal-length (hence non-overlapping) prefixes.
        scopes_out.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        Ok(ImportMap {
            entries,
            scopes: scopes_out,
        })
    }

    /// Look up a bare specifier against `referrer` (the importing
    /// module's serialized base URL; `""` when there is none):
    /// `Ok(Some(url))` when mapped, `Ok(None)` when unmapped,
    /// `Err(msg)` when blocked by a `null` mapping. Scope
    /// selection (spec step 10): the most-specific scope whose
    /// prefix equals the referrer, or ends with `/` and is a
    /// code-unit prefix of it, is tried first; a scope with no
    /// entry for the specifier falls through to the next scope,
    /// but a `null` entry that MATCHES throws immediately — no
    /// fallback to a less-specific scope or to top-level
    /// `"imports"`. Within one scope map the M136 rules hold
    /// (exact beats prefix, longest prefix wins, `null` blocks).
    /// With no matching scope, top-level `"imports"` is tried
    /// (spec step 11).
    pub fn lookup(&self, specifier: &str, referrer: &str) -> Result<Option<String>, String> {
        for (prefix, scope_entries) in &self.scopes {
            if !scope_matches(prefix, referrer) {
                continue;
            }
            match lookup_entries(scope_entries, specifier)? {
                some @ Some(_) => return Ok(some),
                None => continue,
            }
        }
        lookup_entries(&self.entries, specifier)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.scopes.iter().all(|(_, e)| e.is_empty())
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub fn scopes_len(&self) -> usize {
        self.scopes.len()
    }
}

/// Look up a bare specifier in ONE specifier map (a scope's
/// entries, or the top-level entries): `Ok(Some(url))` when
/// mapped, `Ok(None)` when this map has no entry for it,
/// `Err(msg)` when blocked by a `null` mapping. Exact keys win
/// over prefix keys; among prefixes the longest wins (spec).
fn lookup_entries(
    entries: &[(String, ImportMapValue)],
    specifier: &str,
) -> Result<Option<String>, String> {
    for (key, value) in entries {
        if key == specifier {
            return match value {
                ImportMapValue::Url(url) => Ok(Some(url.clone())),
                ImportMapValue::Blocked => Err(format!(
                    "bare specifier blocked by import map: {specifier}"
                )),
            };
        }
    }
    // M139: the longest matching prefix wins, whatever its
    // value is — a `null`-valued prefix that is the LONGEST
    // match BLOCKS (spec); a shorter `null` prefix loses to
    // a longer URL prefix and must not block.
    let mut best: Option<(&str, &ImportMapValue)> = None;
    for (key, value) in entries {
        if !key.ends_with('/') || !specifier.starts_with(key.as_str()) {
            continue;
        }
        if best.is_none_or(|(best_key, _)| key.len() > best_key.len()) {
            best = Some((key, value));
        }
    }
    match best {
        Some((key, ImportMapValue::Url(prefix_url))) => {
            Ok(Some(format!("{prefix_url}{}", &specifier[key.len()..])))
        }
        Some((_, ImportMapValue::Blocked)) => Err(format!(
            "bare specifier blocked by import map: {specifier}"
        )),
        None => Ok(None),
    }
}

/// A scope prefix matches a referrer when it EQUALS the referrer
/// URL, or ends with `/` and is a code-unit prefix of it (spec
/// step 10). A prefix without a trailing slash that merely
/// starts the referrer (`/scope2` vs `/scope2x/r.mjs`) does NOT
/// match.
fn scope_matches(prefix: &str, referrer: &str) -> bool {
    prefix == referrer || (prefix.ends_with('/') && referrer.starts_with(prefix))
}

/// Parse ONE specifier-map entry (top-level or inside a scope):
/// `None` when the entry is invalid (non-bare key, prefix key
/// whose value lacks a trailing `/`, unresolvable value, or a
/// non-string non-null value) — skipped, never fatal.
fn parse_entry(
    key: &str,
    raw: &serde_json::Value,
    base: Option<&veyra_core::VeyraUrl>,
) -> Option<(String, ImportMapValue)> {
    if !is_bare_specifier_key(key) {
        return None;
    }
    let is_prefix = key.ends_with('/');
    let mapped = match raw {
        serde_json::Value::Null => ImportMapValue::Blocked,
        serde_json::Value::String(s) => {
            if is_prefix && !s.ends_with('/') {
                return None;
            }
            let abs = resolve_mapped_value(s, base)?;
            ImportMapValue::Url(abs)
        }
        _ => return None,
    };
    Some((key.to_string(), mapped))
}

/// Resolve a scope key to an absolute `http(s)` URL against the
/// map's base URL, at parse time (like mapped values). `None`
/// when the key is unusable (unresolvable, or not `http(s)` after
/// resolution). A trailing `/` on the raw key is preserved: it
/// is load-bearing for prefix matching, and `VeyraUrl::resolve`
/// / `to_display` normalize it away (the same restore as for
/// mapped prefix values).
fn resolve_scope_prefix(key: &str, base: Option<&veyra_core::VeyraUrl>) -> Option<String> {
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    if let Some(colon) = key.find(':') {
        if !key[..colon].contains(['/', '?', '#']) {
            let scheme = key[..colon].to_ascii_lowercase();
            if scheme != "http" && scheme != "https" {
                return None;
            }
            return parse_url(key).ok().map(|u| {
                let mut s = u.to_display();
                if key.ends_with('/') && !s.ends_with('/') {
                    s.push('/');
                }
                s
            });
        }
    }
    let base = base?;
    base.resolve(key).ok().and_then(|u| {
        let mut s = u.to_display();
        if s.starts_with("http://") || s.starts_with("https://") {
            if key.ends_with('/') && !s.ends_with('/') {
                s.push('/');
            }
            Some(s)
        } else {
            None
        }
    })
}

/// A map key must be a bare specifier (or a bare-specifier prefix
/// ending in `/`): not empty, not a URL (no scheme before any `/`,
/// `?`, `#`), not root-relative or relative.
fn is_bare_specifier_key(key: &str) -> bool {
    if key.is_empty() || key.starts_with('/') || key.starts_with("./") || key.starts_with("../") {
        return false;
    }
    if let Some(colon) = key.find(':') {
        if !key[..colon].contains(['/', '?', '#']) {
            return false;
        }
    }
    true
}

/// Resolve a mapped value string to an absolute `http(s)` URL
/// against the map's base URL. `None` when the value is unusable
/// (unresolvable, or not `http(s)` after resolution). A trailing
/// `/` on the raw value is preserved: `VeyraUrl::resolve` /
/// `to_display` normalize `"./lib/"` to `".../dir/lib"`, but the
/// slash is load-bearing for prefix concatenation AND part of
/// the URL for exact keys, so it is restored when the raw value
/// ends with one.
fn resolve_mapped_value(value: &str, base: Option<&veyra_core::VeyraUrl>) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if let Some(colon) = value.find(':') {
        if !value[..colon].contains(['/', '?', '#']) {
            let scheme = value[..colon].to_ascii_lowercase();
            if scheme != "http" && scheme != "https" {
                return None;
            }
            return parse_url(value).ok().map(|u| {
                let mut s = u.to_display();
                if value.ends_with('/') && !s.ends_with('/') {
                    s.push('/');
                }
                s
            });
        }
    }
    let base = base?;
    base.resolve(value).ok().and_then(|u| {
        let mut s = u.to_display();
        if s.starts_with("http://") || s.starts_with("https://") {
            if value.ends_with('/') && !s.ends_with('/') {
                s.push('/');
            }
            Some(s)
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "http://example.com/dir/page.html";

    fn map(json: &str) -> ImportMap {
        ImportMap::parse(json, BASE).unwrap()
    }

    #[test]
    fn parse_exact_and_prefix_entries() {
        let m = map(
            r#"{"imports": {
                "my-lib": "./lib.js",
                "my-lib/": "./lib/",
                "abs": "https://cdn.example.com/a.js",
                "blocked": null
            }}"#,
        );
        assert_eq!(m.len(), 4);
        assert_eq!(
            m.lookup("my-lib", "").unwrap(),
            Some("http://example.com/dir/lib.js".to_string())
        );
        assert_eq!(
            m.lookup("my-lib/sub.js", "").unwrap(),
            Some("http://example.com/dir/lib/sub.js".to_string())
        );
        assert_eq!(
            m.lookup("abs", "").unwrap(),
            Some("https://cdn.example.com/a.js".to_string())
        );
        assert!(m.lookup("blocked", "").is_err());
        assert_eq!(m.lookup("nope", "").unwrap(), None);
    }

    #[test]
    fn longest_prefix_wins_and_exact_beats_prefix() {
        let m = map(
            r#"{"imports": {
                "my-lib/": "./lib/",
                "my-lib/deep/": "./deep/",
                "my-lib/deep/x.js": "./special.js"
            }}"#,
        );
        assert_eq!(
            m.lookup("my-lib/deep/x.js", "").unwrap(),
            Some("http://example.com/dir/special.js".to_string())
        );
        assert_eq!(
            m.lookup("my-lib/deep/y.js", "").unwrap(),
            Some("http://example.com/dir/deep/y.js".to_string())
        );
        assert_eq!(
            m.lookup("my-lib/z.js", "").unwrap(),
            Some("http://example.com/dir/lib/z.js".to_string())
        );
    }

    /// M139: a `null`-valued PREFIX key blocks when it is the
    /// LONGEST match — the spec's null-prefix rule (M136 §7).
    /// Before M139 the prefix loop skipped `null` values, so
    /// the specifier resolved through a shorter URL prefix
    /// (or fell through to unmapped) instead of failing.
    #[test]
    fn null_prefix_blocks_when_longest_match() {
        let m = map(
            r#"{"imports": {
                "my-lib/": "./lib/",
                "my-lib/nope/": null
            }}"#,
        );
        let err = m.lookup("my-lib/nope/x.js", "").unwrap_err();
        assert!(
            err.contains("blocked by import map"),
            "message: {err}"
        );
        // The shorter URL prefix still resolves its own subtree.
        assert_eq!(
            m.lookup("my-lib/ok.js", "").unwrap(),
            Some("http://example.com/dir/lib/ok.js".to_string())
        );
    }

    /// M139: a `null` prefix that is NOT the longest match must
    /// not block — the longer URL prefix wins (longest-match
    /// rule, applied to values of either kind).
    #[test]
    fn longer_url_prefix_beats_shorter_null_prefix() {
        let m = map(
            r#"{"imports": {
                "my-lib/": null,
                "my-lib/deep/": "./deep/"
            }}"#,
        );
        assert_eq!(
            m.lookup("my-lib/deep/y.js", "").unwrap(),
            Some("http://example.com/dir/deep/y.js".to_string())
        );
        // …while the bare `my-lib/` subtree stays blocked.
        assert!(m.lookup("my-lib/z.js", "").is_err());
    }

    #[test]
    fn invalid_entries_are_skipped_not_fatal() {
        let m = map(
            r#"{"imports": {
                "good": "./good.js",
                "slash-value": "./lib/",
                "bad-scheme": "data:text/javascript,export{}",
                "bad-number": 42,
                "bad-bool": true,
                "/abs-key": "./x.js",
                "./rel-key": "./x.js",
                "https://scheme-key.com/x.js": "./x.js"
            }}"#,
        );
        // "slash-value" is an EXACT key, so the trailing-slash
        // rule (prefix keys only) does not apply to it — it
        // survives. Everything else invalid is skipped.
        assert_eq!(m.len(), 2);
        assert_eq!(
            m.lookup("good", "").unwrap(),
            Some("http://example.com/dir/good.js".to_string())
        );
        assert_eq!(
            m.lookup("slash-value", "").unwrap(),
            Some("http://example.com/dir/lib/".to_string())
        );
        assert_eq!(m.lookup("bad-scheme", "").unwrap(), None);
        assert_eq!(m.lookup("bad-number", "").unwrap(), None);
    }

    #[test]
    fn prefix_value_without_trailing_slash_is_skipped() {
        let m = map(
            r#"{"imports": {
                "my-lib/": "./lib",
                "ok/": "./ok/"
            }}"#,
        );
        assert_eq!(m.len(), 1);
        assert_eq!(m.lookup("my-lib/x.js", "").unwrap(), None);
        assert_eq!(
            m.lookup("ok/x.js", "").unwrap(),
            Some("http://example.com/dir/ok/x.js".to_string())
        );
    }

    #[test]
    fn invalid_document_fails_whole_parse() {
        assert!(ImportMap::parse("{not json", BASE).is_err());
        assert!(ImportMap::parse("{}", BASE).is_err());
        assert!(ImportMap::parse(r#"{"imports": []}"#, BASE).is_err());
        assert!(ImportMap::parse(r#"{"imports": "x"}"#, BASE).is_err());
        assert!(ImportMap::parse(r#"{"scopes": []}"#, BASE).is_err());
        assert!(ImportMap::parse(r#"{"scopes": "x"}"#, BASE).is_err());
        // M173 REVERSES the M136 answer for a scopes-only map:
        // both members are optional per the spec (§8.1.5.2), so
        // a map with ONLY "scopes" is now VALID — it is a usable
        // map, not a failed parse. The M136 test asserted Err
        // here; the spec changed the answer, so the assertion
        // changes with it (not deleted silently).
        let m = ImportMap::parse(r#"{"scopes": {"http://example.com/scope/": {"a": "./a.js"}}}"#, BASE)
            .unwrap();
        assert_eq!(m.len(), 0);
        assert_eq!(m.scopes_len(), 1);
        assert_eq!(
            m.lookup("a", "http://example.com/scope/r.mjs").unwrap(),
            Some("http://example.com/dir/a.js".to_string())
        );
        // …while a map with NEITHER member still fails.
        assert!(ImportMap::parse(r#"{"integrity": {}}"#, BASE).is_err());
    }

    #[test]
    fn relative_values_resolve_against_base_url() {
        let m = map(
            r#"{"imports": {
                "rel": "./vendor/rel.js",
                "parent": "../up.js",
                "root": "/root.js"
            }}"#,
        );
        assert_eq!(
            m.lookup("rel", "").unwrap(),
            Some("http://example.com/dir/vendor/rel.js".to_string())
        );
        assert_eq!(
            m.lookup("parent", "").unwrap(),
            Some("http://example.com/up.js".to_string())
        );
        assert_eq!(
            m.lookup("root", "").unwrap(),
            Some("http://example.com/root.js".to_string())
        );
    }

    /// M173: the spec's example table (HTML §8.1.5.2) — the
    /// most-specific matching scope wins, then top-level
    /// `"imports"`; a non-matching referrer sees top-level only.
    fn scoped_map() -> ImportMap {
        map(
            r#"{"imports": {
                "a": "./top-a.js",
                "b": "./top-b.js",
                "c": "./top-c.js",
                "x": "./top-x.js",
                "lib/": "./top-lib/"
            }, "scopes": {
                "/scope2/": {
                    "a": "./scope2-a.js",
                    "x": null
                },
                "/scope2/scope3/": {
                    "b": "./scope3-b.js",
                    "lib/": "./scope3-lib/"
                }
            }}"#,
        )
    }

    #[test]
    fn scopes_most_specific_wins_then_top_level() {
        let m = scoped_map();
        assert_eq!(m.scopes_len(), 2);
        let s2 = "http://example.com/scope2/r.mjs";
        let s3 = "http://example.com/scope2/scope3/r.mjs";
        let s1 = "http://example.com/scope1/r.mjs";
        // Referrer under /scope2/: `a` from the scope, `b`/`c`
        // top-level.
        assert_eq!(
            m.lookup("a", s2).unwrap(),
            Some("http://example.com/dir/scope2-a.js".to_string())
        );
        assert_eq!(
            m.lookup("b", s2).unwrap(),
            Some("http://example.com/dir/top-b.js".to_string())
        );
        assert_eq!(
            m.lookup("c", s2).unwrap(),
            Some("http://example.com/dir/top-c.js".to_string())
        );
        // Referrer under /scope2/scope3/: `a` from /scope2/
        // (the deeper scope has no `a`), `b` from the deeper
        // scope, `c` top-level.
        assert_eq!(
            m.lookup("a", s3).unwrap(),
            Some("http://example.com/dir/scope2-a.js".to_string())
        );
        assert_eq!(
            m.lookup("b", s3).unwrap(),
            Some("http://example.com/dir/scope3-b.js".to_string())
        );
        assert_eq!(
            m.lookup("c", s3).unwrap(),
            Some("http://example.com/dir/top-c.js".to_string())
        );
        // Referrer under /scope1/: no scope matches — all
        // top-level.
        assert_eq!(
            m.lookup("a", s1).unwrap(),
            Some("http://example.com/dir/top-a.js".to_string())
        );
        // No referrer at all: top-level only.
        assert_eq!(
            m.lookup("a", "").unwrap(),
            Some("http://example.com/dir/top-a.js".to_string())
        );
    }

    #[test]
    fn scope_null_blocks_without_fallback() {
        let m = scoped_map();
        // `x` is null in /scope2/ AND mapped top-level: the
        // scope match throws immediately, no fallback.
        let err = m
            .lookup("x", "http://example.com/scope2/r.mjs")
            .unwrap_err();
        assert!(err.contains("blocked by import map"), "message: {err}");
        // The same specifier from a non-matching referrer sees
        // the top-level mapping — the null does not block.
        assert_eq!(
            m.lookup("x", "http://example.com/scope1/r.mjs")
                .unwrap(),
            Some("http://example.com/dir/top-x.js".to_string())
        );
    }

    #[test]
    fn shorter_null_loses_to_more_specific_mapping() {
        let m = map(
            r#"{"imports": {"y": "./top-y.js", "z": "./top-z.js"},
                "scopes": {
                    "/scope2/": {"y": null, "z": null},
                    "/scope2/scope3/": {"y": "./scope3-y.js"}
                }}"#,
        );
        let s3 = "http://example.com/scope2/scope3/r.mjs";
        let s2 = "http://example.com/scope2/r.mjs";
        // More-specific scope maps `y`: the less-specific null
        // never blocks.
        assert_eq!(
            m.lookup("y", s3).unwrap(),
            Some("http://example.com/dir/scope3-y.js".to_string())
        );
        // The more-specific scope has NO entry for `z`: the
        // lookup falls through to the less-specific scope, whose
        // null DOES block (no fallback to top-level either).
        let err = m.lookup("z", s3).unwrap_err();
        assert!(err.contains("blocked by import map"), "message: {err}");
        // From /scope2/ directly, both nulls block.
        assert!(m.lookup("y", s2).is_err());
        assert!(m.lookup("z", s2).is_err());
    }

    #[test]
    fn scope_exact_prefix_matches_referrer() {
        let m = map(
            r#"{"imports": {"a": "./top-a.js"},
                "scopes": {
                    "http://example.com/scope2/r.mjs": {"a": "./exact-a.js"},
                    "/scope2": {"a": "./noslash-a.js"}
                }}"#,
        );
        // Referrer EXACTLY equal to a scope prefix (no trailing
        // `/` on the referrer) matches the scope.
        assert_eq!(
            m.lookup("a", "http://example.com/scope2/r.mjs")
                .unwrap(),
            Some("http://example.com/dir/exact-a.js".to_string())
        );
        // A prefix WITHOUT a trailing slash that merely starts
        // the referrer does NOT match ("/scope2" vs
        // "/scope2x/...").
        assert_eq!(
            m.lookup("a", "http://example.com/scope2x/r.mjs")
                .unwrap(),
            Some("http://example.com/dir/top-a.js".to_string())
        );
        // …and the no-slash scope only matches its exact URL.
        assert_eq!(
            m.lookup("a", "http://example.com/scope2").unwrap(),
            Some("http://example.com/dir/noslash-a.js".to_string())
        );
    }

    #[test]
    fn invalid_scope_entries_are_skipped() {
        let m = map(
            r#"{"imports": {"a": "./top-a.js"},
                "scopes": {
                    "": {"a": "./empty-a.js"},
                    "data:text/javascript,export{}": {"a": "./data-a.js"},
                    "ftp://example.com/scope/": {"a": "./ftp-a.js"},
                    "bad-value": "not-an-object",
                    "/good/": {"a": "./good-a.js"}
                }}"#,
        );
        // Only the one valid scope survives.
        assert_eq!(m.scopes_len(), 1);
        assert_eq!(
            m.lookup("a", "http://example.com/good/r.mjs")
                .unwrap(),
            Some("http://example.com/dir/good-a.js".to_string())
        );
        // Referrers under the skipped scopes fall through to
        // top-level.
        assert_eq!(
            m.lookup("a", "http://example.com/scope/r.mjs")
                .unwrap(),
            Some("http://example.com/dir/top-a.js".to_string())
        );
    }

    #[test]
    fn scope_prefix_keys_follow_longest_prefix() {
        let m = map(
            r#"{"imports": {"lib/": "./top-lib/"},
                "scopes": {"/scope2/": {
                    "lib/": "./s2-lib/",
                    "lib/deep/": "./s2-deep/"
                }}}"#,
        );
        let s2 = "http://example.com/scope2/r.mjs";
        assert_eq!(
            m.lookup("lib/deep/x.js", s2).unwrap(),
            Some("http://example.com/dir/s2-deep/x.js".to_string())
        );
        assert_eq!(
            m.lookup("lib/y.js", s2).unwrap(),
            Some("http://example.com/dir/s2-lib/y.js".to_string())
        );
        // Outside the scope, the top-level prefix applies.
        assert_eq!(
            m.lookup("lib/y.js", "http://example.com/scope1/r.mjs")
                .unwrap(),
            Some("http://example.com/dir/top-lib/y.js".to_string())
        );
    }

    #[test]
    fn scopes_only_map_resolves_and_top_level_fails() {
        let m = map(
            r#"{"scopes": {
                "/scope2/": {"a": "./scope2-a.js"}
            }}"#,
        );
        assert_eq!(
            m.lookup("a", "http://example.com/scope2/r.mjs")
                .unwrap(),
            Some("http://example.com/dir/scope2-a.js".to_string())
        );
        // No top-level imports exist: an unscoped specifier is
        // unmapped, not an error at parse time.
        assert_eq!(
            m.lookup("a", "http://example.com/scope1/r.mjs")
                .unwrap(),
            None
        );
        assert!(!m.is_empty());
    }
}
