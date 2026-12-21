//! Qualified-name validation for `document.createElementNS` (M86).
//!
//! Pure Rust, no Boa types: the DOM Standard "validate and extract"
//! algorithm, with the error reported as its spec name
//! (`"InvalidCharacterError"` / `"NamespaceError"`). The caller turns
//! the name into a thrown named `Error` via `throw_named`.

use crate::node::{XML_NS, XMLNS_NS};

/// The characters `createElement` already rejects (M86 plan §0.6):
/// a qualified name containing any of these is not a `Name`.
const INVALID_QNAME_CHARS: &[char] = &[' ', '<', '>', '/', '=', '"', '\'', '\t', '\n', '\r'];

/// Split a qualified name on its FIRST `:` into `(prefix, localName)`.
/// Returns `(None, qualifiedName)` when there is no colon.
pub fn split_qualified_name(qualified_name: &str) -> (Option<&str>, &str) {
    match qualified_name.split_once(':') {
        Some((prefix, local)) => (Some(prefix), local),
        None => (None, qualified_name),
    }
}

/// Validate `qualified_name` against `namespace` (the `createElementNS`
/// namespace argument as passed: `None` = null/undefined/empty, i.e.
/// the HTML namespace after resolution).
///
/// On success returns `(prefix, localName)` — `prefix` is `None` when
/// there is no colon. On failure returns the spec error name.
///
/// Rules (DOM Standard "validate and extract", in order):
/// 1. empty, or containing an invalid character, or more than one `:`,
///    or an empty prefix, or an empty local name → `InvalidCharacterError`;
/// 2. prefix present with a null namespace → `NamespaceError`;
/// 3. prefix `"xml"` with a namespace other than the XML namespace →
///    `NamespaceError`;
/// 4. qualified name or prefix `"xmlns"` with a namespace other than the
///    XMLNS namespace → `NamespaceError`;
/// 5. the XMLNS namespace with neither the qualified name nor the prefix
///    `"xmlns"` → `NamespaceError`.
/// Steps 4–5 are the spec-full form of the plan §0.6 shorthand
/// ("`xmlns` → `NamespaceError`"): `createElementNS(XMLNS_NS, "xmlns")`
/// is valid per spec and must not throw.
pub fn validate_qualified_name(
    qualified_name: &str,
    namespace: Option<&str>,
) -> Result<(Option<String>, String), &'static str> {
    if qualified_name.is_empty()
        || qualified_name.chars().any(|c| INVALID_QNAME_CHARS.contains(&c))
    {
        return Err("InvalidCharacterError");
    }
    let (prefix, local) = split_qualified_name(qualified_name);
    if qualified_name.matches(':').count() > 1 || local.is_empty() {
        return Err("InvalidCharacterError");
    }
    if let Some(p) = prefix {
        if p.is_empty() {
            return Err("InvalidCharacterError");
        }
        if namespace.is_none() {
            return Err("NamespaceError");
        }
    }
    let ns = namespace.unwrap_or("");
    if prefix == Some("xml") && ns != XML_NS {
        return Err("NamespaceError");
    }
    let is_xmlns = qualified_name == "xmlns" || prefix == Some("xmlns");
    if is_xmlns && ns != XMLNS_NS {
        return Err("NamespaceError");
    }
    if ns == XMLNS_NS && !is_xmlns {
        return Err("NamespaceError");
    }
    Ok((prefix.map(str::to_string), local.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SVG: &str = "http://www.w3.org/2000/svg";

    #[test]
    fn plain_names_have_no_prefix() {
        assert_eq!(
            validate_qualified_name("svg", Some(SVG)),
            Ok((None, "svg".to_string()))
        );
        assert_eq!(
            validate_qualified_name("div", None),
            Ok((None, "div".to_string()))
        );
    }

    #[test]
    fn prefixed_name_splits_on_first_colon() {
        assert_eq!(
            validate_qualified_name("x:rect", Some(SVG)),
            Ok((Some("x".to_string()), "rect".to_string()))
        );
    }

    #[test]
    fn empty_name_is_invalid_character() {
        assert_eq!(
            validate_qualified_name("", Some(SVG)),
            Err("InvalidCharacterError")
        );
    }

    #[test]
    fn forbidden_characters_are_invalid_character() {
        for bad in ["a b", "a<b", "a>b", "a/b", "a=b", "a\"b", "a'b", "a\tb", "a\nb", "a\rb"] {
            assert_eq!(
                validate_qualified_name(bad, Some(SVG)),
                Err("InvalidCharacterError"),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn two_colons_or_empty_parts_are_invalid_character() {
        assert_eq!(
            validate_qualified_name("a:b:c", Some(SVG)),
            Err("InvalidCharacterError")
        );
        assert_eq!(
            validate_qualified_name("a:", Some(SVG)),
            Err("InvalidCharacterError")
        );
        assert_eq!(
            validate_qualified_name(":b", Some(SVG)),
            Err("InvalidCharacterError")
        );
    }

    #[test]
    fn prefix_without_namespace_is_namespace_error() {
        assert_eq!(
            validate_qualified_name("x:rect", None),
            Err("NamespaceError")
        );
    }

    #[test]
    fn xml_prefix_needs_the_xml_namespace() {
        assert_eq!(
            validate_qualified_name("xml:foo", Some(SVG)),
            Err("NamespaceError")
        );
        assert_eq!(
            validate_qualified_name("xml:foo", Some(XML_NS)),
            Ok((Some("xml".to_string()), "foo".to_string()))
        );
    }

    #[test]
    fn xmlns_name_needs_the_xmlns_namespace() {
        assert_eq!(
            validate_qualified_name("xmlns", Some(SVG)),
            Err("NamespaceError")
        );
        // "x:xmlns": neither the qualified name ("x:xmlns") nor the
        // prefix ("x") IS "xmlns", so step 10 does not throw — the
        // local name "xmlns" is not reserved on its own.
        assert_eq!(
            validate_qualified_name("x:xmlns", Some(SVG)),
            Ok((Some("x".to_string()), "xmlns".to_string()))
        );
        assert_eq!(
            validate_qualified_name("xmlns", Some(XMLNS_NS)),
            Ok((None, "xmlns".to_string()))
        );
        assert_eq!(
            validate_qualified_name("xmlns:foo", Some(XMLNS_NS)),
            Ok((Some("xmlns".to_string()), "foo".to_string()))
        );
        // "x:xmlns" is neither the qualified name "xmlns" nor the
        // prefix "xmlns", so the XMLNS namespace rejects it (step 5).
        assert_eq!(
            validate_qualified_name("x:xmlns", Some(XMLNS_NS)),
            Err("NamespaceError")
        );
    }

    #[test]
    fn xmlns_namespace_with_other_names_is_namespace_error() {
        assert_eq!(
            validate_qualified_name("foo", Some(XMLNS_NS)),
            Err("NamespaceError")
        );
    }

    #[test]
    fn from_uri_resolves_the_known_uris() {
        use crate::node::Namespace;
        // Null / undefined / "" is the DOM null namespace (WPT
        // `Document-createElementNS.html`: namespaceURI null, plain
        // Element) — NOT the HTML namespace.
        assert_eq!(Namespace::from_uri(None), None);
        assert_eq!(Namespace::from_uri(Some("")), None);
        assert_eq!(
            Namespace::from_uri(Some("http://www.w3.org/1999/xhtml")),
            Some(Namespace::Html)
        );
        assert_eq!(Namespace::from_uri(Some(SVG)), Some(Namespace::Svg));
        assert_eq!(
            Namespace::from_uri(Some("http://www.w3.org/1998/Math/MathML")),
            Some(Namespace::MathMl)
        );
        assert_eq!(
            Namespace::from_uri(Some("urn:example:foo")),
            Some(Namespace::Other("urn:example:foo".to_string()))
        );
    }

    #[test]
    fn namespace_uri_round_trips() {
        use crate::node::Namespace;
        assert_eq!(
            Namespace::Other("urn:example:foo".to_string()).uri(),
            "urn:example:foo"
        );
        assert_eq!(Namespace::Svg.uri(), SVG);
    }
}
