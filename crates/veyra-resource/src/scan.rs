//! Preload scanner (M46): a conservative scan of RAW HTML bytes for
//! subresource URLs — `<link rel=stylesheet href>`, `<script src>`,
//! `<img src>` — WITHOUT a full parse.
//!
//! It mirrors `collect_resources` exactly where the two overlap:
//! same tag/attribute rules (link needs a `stylesheet` rel token;
//! script needs a classic or `module` type; img needs a non-empty
//! `src`), same URL resolution (`resolve_url` against the document
//! URL), `javascript:` never fetched, dedup by (url, kind),
//! document order, capped at `MAX_SCAN_REQUESTS` (mirrors the
//! loader's 512/doc cap). M213: `<base href>` honored like the
//! collector (first base wins, applies document-wide), and
//! `<img>` emits the chosen `srcset` candidate (800px viewport
//! approximation — a wrong guess only warms the cache).
//!
//! Differences (all in the SAFE direction — false negatives, never
//! false positives): only `http(s)` URLs are emitted (the loader
//! handles `data:` inline and rejects other schemes itself, so the
//! preload thread never needs them); anything the byte scanner
//! cannot parse cleanly is SKIPPED (malformed tags, unclosed
//! quotes, EOF inside a tag); the scanner records nothing —
//! `javascript:` and unresolvable candidates are left for
//! `collect_resources` to record after parse, so
//! `resource_errors()` is identical with or without the preload.
//! The scanner executes nothing.
//!
//! What is skipped is defined by the TOKENIZER, not by the spec:
//! the skip set is exactly `is_raw_text_element` + `is_rcdata_element`
//! (`veyra-html/src/tokenizer.rs`) plus the `<plaintext>` special
//! case (tokenizer.rs:167). Content of those elements is character
//! data — a `<img` string inside a script/textarea/title is NOT an
//! element, and the scanner must not mistake it for one.
//! Conversely, `<noscript>` content is ordinary DOM in Veyra
//! (scripting disabled, tokenizer.rs/tree_builder.rs) and
//! `<template>` content is parsed as direct children of the
//! template element (tree_builder.rs doc) — both are SCANNED,
//! because `collect_resources` collects from them too.

use std::collections::HashSet;

use veyra_core::{img_source_url, parse_url};

use super::loader::{resolve_url, ResourceKind, ResourceRequest, CLASSIC_TYPES};

/// Max requests the scanner emits per document — mirrors
/// `ResourceLoader::max_resources` (512/doc). The loader still
/// enforces its own cap at collection time; this bound only
/// limits speculative preload work.
pub const MAX_SCAN_REQUESTS: usize = 512;

/// Elements whose content is raw text or RCDATA in Veyra's
/// tokenizer — never scanned (see module docs).
const RAW_TEXT_TAGS: &[&str] = &[
    "script", "style", "xmp", "iframe", "noembed", "noframes", // raw text
    "title", "textarea", // RCDATA
    "plaintext", // everything after the tag is character data
];

/// Scan raw HTML for subresource URLs. Returns the requests in
/// document order, deduplicated by (url, kind), each resolved
/// against `base_url`. `context_id` is copied into every request
/// (M42 partitioning — the preload thread fetches under the same
/// context as the document).
pub fn scan_resources(html: &str, base_url: &str, context_id: &str) -> Vec<ResourceRequest> {
    let bytes = html.as_bytes();
    // M213: raw candidates first, resolved after the pass — a
    // `<base href>` applies document-wide even to resources
    // before it (collector parity), so resolution must wait
    // until the first base is known.
    let mut raw_candidates: Vec<(String, ResourceKind)> = Vec::new();
    let mut base_href: Option<String> = None;
    let mut out: Vec<ResourceRequest> = Vec::new();
    let mut seen: HashSet<(String, ResourceKind)> = HashSet::new();
    let mut i = 0usize;
    let n = bytes.len();
    while i < n {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if i + 1 >= n {
            break;
        }
        match bytes[i + 1] {
            b'!' => {
                // Comment `<!-- ... -->`, CDATA `<![CDATA[ ... ]]>`,
                // doctype / bogus comment `<!...>` — skip to the end.
                if html[i..].starts_with("<!-->") {
                    i += 5; // Abruptly-closed empty comment.
                } else if html[i..].starts_with("<!--->") {
                    i += 6; // Abruptly-closed empty comment.
                } else if html[i..].starts_with("<!--") {
                    i = skip_until(bytes, i + 4, "-->");
                } else if html[i..].starts_with("<![CDATA[") {
                    i = skip_until(bytes, i + 9, "]]>");
                } else {
                    // Doctype / bogus comment: quote-aware to '>'.
                    i = skip_tag(bytes, i);
                }
            }
            b'/' | b'?' => {
                // End tag / bogus comment: quote-aware to '>'.
                i = skip_tag(bytes, i);
            }
            b'a'..=b'z' | b'A'..=b'Z' => match parse_start_tag(bytes, i) {
                Some((tag, next)) => {
                    if base_href.is_none() && tag.name.eq_ignore_ascii_case("base") {
                        if let Some(h) = attr(&tag, "href") {
                            base_href = Some(
                                veyra_html::entities::decode_entities_in_attribute(h),
                            );
                        }
                    }
                    if raw_candidates.len() < MAX_SCAN_REQUESTS {
                        maybe_collect(&tag, &mut raw_candidates);
                    }
                    i = next;
                    if is_raw_text(&tag.name) {
                        // The tag's content is character data: skip
                        // to its end tag (the main loop then handles
                        // the end tag itself).
                        i = skip_raw_text(bytes, i, &tag.name);
                    }
                }
                // Malformed tag — skip quote-aware to '>' and move on.
                None => i = skip_tag(bytes, i),
            },
            // '<' + anything else: literal text.
            _ => i += 1,
        }
    }
    let doc_base = match &base_href {
        Some(href) if !href.trim().is_empty() => parse_url(base_url)
            .ok()
            .and_then(|b| b.resolve(href.trim()).ok())
            .map(|u| u.to_display())
            .unwrap_or_else(|| base_url.to_string()),
        _ => base_url.to_string(),
    };
    let base = parse_url(&doc_base).ok();
    for (decoded, kind) in raw_candidates {
        if out.len() >= MAX_SCAN_REQUESTS {
            break;
        }
        let scheme = decoded.trim().split(':').next().unwrap_or("");
        if scheme.eq_ignore_ascii_case("javascript") {
            continue;
        }
        let Ok(url) = resolve_url(base.as_ref(), &decoded) else {
            continue;
        };
        let url_scheme = url.split(':').next().unwrap_or("");
        if !(url_scheme.eq_ignore_ascii_case("http") || url_scheme.eq_ignore_ascii_case("https")) {
            continue;
        }
        if seen.insert((url.clone(), kind)) {
            out.push(ResourceRequest {
                url,
                kind,
                referrer: base_url.to_string(),
                context_id: context_id.to_string(),
                request_id: None,
                method: "GET".to_string(),
                body: None,
                module_credentials: None,
                referrer_policy: None,
                top_level: None,
                headers: Vec::new(),
            });
        }
    }
    out
}

/// One parsed start tag, borrowing its name + attribute values
/// from the input (no allocation — the scan runs once per
/// navigation and must stay cheap).
struct ParsedTag<'a> {
    name: &'a str,
    attrs: Vec<(&'a str, &'a str)>,
}

fn is_raw_text(name: &str) -> bool {
    RAW_TEXT_TAGS.iter().any(|t| t.eq_ignore_ascii_case(name))
}

fn attr<'a>(tag: &'a ParsedTag<'a>, name: &str) -> Option<&'a str> {
    tag.attrs
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| *v)
}

/// Collect one raw candidate for a start tag, if it is a
/// subresource the loader would collect: `<link
/// rel=stylesheet href>`, `<script src>` (classic or module
/// type), `<img>` (srcset choice / src), `<input type=image
/// src>`. Resolution/dedup happens in `scan_resources` after
/// the pass (M213 base handling).
fn maybe_collect(tag: &ParsedTag, out: &mut Vec<(String, ResourceKind)>) {
    let (raw, kind): (String, ResourceKind) = if tag.name.eq_ignore_ascii_case("link") {
        let rel = attr(tag, "rel").unwrap_or("");
        let rel = veyra_html::entities::decode_entities_in_attribute(rel);
        let is_sheet = rel
            .split_ascii_whitespace()
            .any(|r| r.eq_ignore_ascii_case("stylesheet"));
        if !is_sheet {
            return;
        }
        match attr(tag, "href") {
            Some(h) if !h.is_empty() => (h.to_string(), ResourceKind::Stylesheet),
            _ => return,
        }
    } else if tag.name.eq_ignore_ascii_case("script") {
        let src = match attr(tag, "src") {
            Some(s) if !s.is_empty() => s,
            _ => return,
        };
        let type_attr = attr(tag, "type").unwrap_or("");
        let type_attr = veyra_html::entities::decode_entities_in_attribute(type_attr);
        if !(type_attr.eq_ignore_ascii_case("module")
            || CLASSIC_TYPES.iter().any(|t| t.eq_ignore_ascii_case(type_attr.as_str())))
        {
            return;
        }
        (src.to_string(), ResourceKind::Script)
    } else if tag.name.eq_ignore_ascii_case("img") {
        // M213: srcset candidate (entity-decoded first, like
        // every attribute the collector sees).
        let dec = |v: Option<&str>| {
            v.map(|x| veyra_html::entities::decode_entities_in_attribute(x))
        };
        match img_source_url(
            dec(attr(tag, "src")).as_deref(),
            dec(attr(tag, "srcset")).as_deref(),
            dec(attr(tag, "sizes")).as_deref(),
            800.0,
        ) {
            Some(s) => (s, ResourceKind::Image),
            None => return,
        }
    } else if tag.name.eq_ignore_ascii_case("input") {
        // M56 (Tier 2): <input type=image> srcs are preloaded
        // like <img> srcs. The `type` value is decoded with the
        // tokenizer's own function first, exactly like the
        // `script` arm above — the raw byte value may carry
        // entities.
        let type_attr = attr(tag, "type").unwrap_or("");
        let type_attr = veyra_html::entities::decode_entities_in_attribute(type_attr);
        if !type_attr.eq_ignore_ascii_case("image") {
            return;
        }
        match attr(tag, "src") {
            Some(s) if !s.is_empty() => (s.to_string(), ResourceKind::Image),
            _ => return,
        }
    } else {
        return;
    };
    // The DOM attribute value the collector sees is ENTITY-DECODED
    // by the tokenizer (`&amp;` -> `&`, `&#38;` -> `&`, ...). The
    // raw byte value MUST be decoded with the tokenizer's OWN
    // function before any check or resolution, or the preload
    // fetches the WRONG URL: Wikipedia's subresource query strings
    // are full of `&amp;` (45/50 URLs differed), the preload stored
    // them under wrong cache keys, and the loader re-fetched
    // everything — a ~3 s regression on Wikipedia goto, diagnosed
    // with temporary phase timers (see PRELOAD_EVALUATION.md §9).
    // Decoding
    // first also makes the `javascript:` check exact: the collector
    // rejects `javascript&#58;...` (decoded), and so must the
    // scanner — checking the raw value would let it through as a
    // false positive.
    let decoded = veyra_html::entities::decode_entities_in_attribute(&raw);
    if decoded.is_empty() {
        return;
    }
    out.push((decoded, kind));
}

/// Parse a start tag at `bytes[start]` (which is `<`). Returns the
/// tag + the index just past `>`. Returns `None` on malformed
/// input (EOF inside the tag, unclosed quote) — the caller then
/// skips to `>` and moves on (false negative, never a wrong
/// request). Attribute rules follow the HTML tokeniser: names
/// end at whitespace / `/` / `>` / `=`; values may be double- or
/// single-quoted, or unquoted; a missing value is `""`; the FIRST
/// duplicate attribute wins.
fn parse_start_tag<'a>(bytes: &'a [u8], start: usize) -> Option<(ParsedTag<'a>, usize)> {
    let n = bytes.len();
    let mut j = start + 1;
    let name_start = j;
    while j < n && bytes[j].is_ascii_alphanumeric() {
        j += 1;
    }
    if j == name_start {
        return None;
    }
    let name = std::str::from_utf8(&bytes[name_start..j]).ok()?;
    let mut attrs: Vec<(&str, &str)> = Vec::new();
    loop {
        while j < n && matches!(bytes[j], b' ' | b'\t' | b'\n' | b'\x0c' | b'\r') {
            j += 1;
        }
        if j >= n {
            return None; // EOF inside the tag.
        }
        match bytes[j] {
            b'>' => return Some((ParsedTag { name, attrs }, j + 1)),
            b'/' => {
                j += 1;
                if j < n && bytes[j] == b'>' {
                    return Some((ParsedTag { name, attrs }, j + 1));
                }
            }
            _ => {
                let a_start = j;
                while j < n
                    && !matches!(
                        bytes[j],
                        b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'/' | b'>' | b'='
                    )
                {
                    j += 1;
                }
                if j == a_start {
                    return None;
                }
                let attr_name = std::str::from_utf8(&bytes[a_start..j]).ok()?;
                while j < n && matches!(bytes[j], b' ' | b'\t' | b'\n' | b'\x0c' | b'\r') {
                    j += 1;
                }
                let mut value = "";
                if j < n && bytes[j] == b'=' {
                    j += 1;
                    while j < n && matches!(bytes[j], b' ' | b'\t' | b'\n' | b'\x0c' | b'\r') {
                        j += 1;
                    }
                    if j >= n {
                        return None;
                    }
                    match bytes[j] {
                        b'"' | b'\'' => {
                            let q = bytes[j];
                            j += 1;
                            let v_start = j;
                            while j < n && bytes[j] != q {
                                j += 1;
                            }
                            if j >= n {
                                return None; // Unclosed quote.
                            }
                            value = std::str::from_utf8(&bytes[v_start..j]).ok()?;
                            j += 1; // Closing quote.
                        }
                        b'>' => {
                            // `<img src=>` — empty value; the loop
                            // closes the tag on the next iteration.
                        }
                        _ => {
                            let v_start = j;
                            while j < n
                                && !matches!(
                                    bytes[j],
                                    b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'>'
                                )
                            {
                                j += 1;
                            }
                            value = std::str::from_utf8(&bytes[v_start..j]).ok()?;
                        }
                    }
                }
                if !attrs.iter().any(|(n, _)| n.eq_ignore_ascii_case(attr_name)) {
                    attrs.push((attr_name, value));
                }
            }
        }
    }
}

/// Skip to the first occurrence of `needle` at or after `from`;
/// returns the index just past it, or the end of input.
fn skip_until(bytes: &[u8], from: usize, needle: &str) -> usize {
    let nb = needle.as_bytes();
    let n = bytes.len();
    if nb.is_empty() || from >= n {
        return n;
    }
    let mut j = from;
    while j + nb.len() <= n {
        if &bytes[j..j + nb.len()] == nb {
            return j + nb.len();
        }
        j += 1;
    }
    n
}

/// Skip to just past the next `>` (quote-aware — a `>` inside a
/// quoted value does not close the tag); returns the end of input
/// if there is none.
fn skip_tag(bytes: &[u8], mut j: usize) -> usize {
    let n = bytes.len();
    let mut quote: Option<u8> = None;
    while j < n {
        match (quote, bytes[j]) {
            (None, b'"') | (None, b'\'') => quote = Some(bytes[j]),
            (Some(q), b) if b == q => quote = None,
            (None, b'>') => return j + 1,
            _ => {}
        }
        j += 1;
    }
    n
}

/// Skip raw-text / RCDATA content starting at `from`: find the
/// end tag `</name` (case-insensitive, followed by whitespace,
/// `/`, `>` or EOF) and return ITS index (the main loop then
/// handles the end tag itself). Returns the end of input if the
/// end tag never appears (`<plaintext>` never has one).
fn skip_raw_text(bytes: &[u8], from: usize, name: &str) -> usize {
    let n = bytes.len();
    let name_bytes = name.as_bytes();
    let mut j = from;
    while j + 1 < n {
        if bytes[j] == b'<' && bytes[j + 1] == b'/' {
            let end = j + 2 + name_bytes.len();
            if end <= n && bytes[j + 2..end].eq_ignore_ascii_case(name_bytes) {
                if end >= n
                    || matches!(bytes[end], b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'/' | b'>')
                {
                    return j;
                }
            }
        }
        j += 1;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader::collect_resources;
    use veyra_html::parse_document;

    const BASE: &str = "https://example.com/dir/page.html";
    const CTX: &str = "ctx-1";

    fn urls(reqs: &[ResourceRequest]) -> Vec<&str> {
        reqs.iter().map(|r| r.url.as_str()).collect()
    }

    fn kinds(reqs: &[ResourceRequest]) -> Vec<ResourceKind> {
        reqs.iter().map(|r| r.kind).collect()
    }

    #[test]
    fn basic_three_kinds_in_order() {
        let html = r#"<html><head>
            <link rel="stylesheet" href="a.css">
            <script src="/b.js"></script>
            </head><body><img src="https://cdn.example.com/c.png"></body></html>"#;
        let reqs = scan_resources(html, BASE, CTX);
        assert_eq!(
            urls(&reqs),
            vec![
                "https://example.com/dir/a.css",
                "https://example.com/b.js",
                "https://cdn.example.com/c.png",
            ]
        );
        assert_eq!(
            kinds(&reqs),
            vec![
                ResourceKind::Stylesheet,
                ResourceKind::Script,
                ResourceKind::Image,
            ]
        );
        assert!(reqs.iter().all(|r| r.context_id == CTX && r.referrer == BASE));
    }

    #[test]
    fn comments_and_cdata_are_not_scanned() {
        let html = r#"<!-- <img src="a.png"> <link rel="stylesheet" href="b.css"> -->
            <![CDATA[ <script src="c.js"></script> ]]>
            <img src="real.png">"#;
        let reqs = scan_resources(html, BASE, CTX);
        assert_eq!(urls(&reqs), vec!["https://example.com/dir/real.png"]);
    }

    #[test]
    fn script_string_and_textarea_title_are_not_scanned() {
        let html = r#"<script>var s = "<img src='fake.png'>";</script>
            <script src="real.js"></script>
            <textarea><img src="fake2.png"></textarea>
            <title><link rel="stylesheet" href="fake.css"></title>
            <img src="real2.png">"#;
        let reqs = scan_resources(html, BASE, CTX);
        assert_eq!(
            urls(&reqs),
            vec![
                "https://example.com/dir/real.js",
                "https://example.com/dir/real2.png",
            ]
        );
    }

    #[test]
    fn noscript_and_template_are_scanned_like_the_parser() {
        // Veyra parses <noscript> content as ordinary DOM and
        // <template> content as direct children, so the collector
        // collects from both — the scanner must too.
        let html = r#"<noscript><img src="n.png"></noscript>
            <template><link rel="stylesheet" href="t.css"></template>"#;
        let reqs = scan_resources(html, BASE, CTX);
        assert_eq!(
            urls(&reqs),
            vec![
                "https://example.com/dir/n.png",
                "https://example.com/dir/t.css",
            ]
        );
    }

    #[test]
    fn plaintext_swallows_the_rest() {
        let html = r#"<plaintext><img src="gone.png"><link rel="stylesheet" href="gone.css">"#;
        assert!(scan_resources(html, BASE, CTX).is_empty());
    }

    #[test]
    fn javascript_and_data_and_other_schemes_never_emitted() {
        let html = r#"<img src="javascript:alert(1)">
            <img src="data:image/png;base64,AAAA">
            <script src="ftp://example.com/x.js"></script>
            <img src="about:blank">"#;
        assert!(scan_resources(html, BASE, CTX).is_empty());
    }

    #[test]
    fn link_rel_tokens_and_script_types() {
        let html = r#"<link rel="alternate stylesheet" href="a.css">
            <link rel="icon" href="favicon.ico">
            <link rel="stylesheet" href="">
            <script type="module" src="m.js"></script>
            <script type="importmap" src="i.js"></script>
            <script type="TEXT/JAVASCRIPT" src="c.js"></script>
            <script src="plain.js"></script>"#;
        let reqs = scan_resources(html, BASE, CTX);
        assert_eq!(
            urls(&reqs),
            vec![
                "https://example.com/dir/a.css",
                "https://example.com/dir/m.js",
                "https://example.com/dir/c.js",
                "https://example.com/dir/plain.js",
            ]
        );
    }

    #[test]
    fn quotes_case_and_gt_in_value() {
        let html = r#"<IMG SRC='UP.PNG' ALT="a>b">
            <img src=/unquoted.png>
            <img src="spaced.png" >
            <link REL="stylesheet" HREF="case.css">"#;
        let reqs = scan_resources(html, BASE, CTX);
        assert_eq!(
            urls(&reqs),
            vec![
                "https://example.com/dir/UP.PNG",
                "https://example.com/unquoted.png",
                "https://example.com/dir/spaced.png",
                "https://example.com/dir/case.css",
            ]
        );
    }

    #[test]
    fn dedup_by_url_and_kind() {
        let html = r#"<img src="a.png"><img src="a.png">
            <script src="a.png"></script><img src="a.png">"#;
        let reqs = scan_resources(html, BASE, CTX);
        // Same URL twice as img -> once; same URL as script -> its own kind.
        assert_eq!(
            urls(&reqs),
            vec![
                "https://example.com/dir/a.png",
                "https://example.com/dir/a.png",
            ]
        );
        assert_eq!(
            kinds(&reqs),
            vec![ResourceKind::Image, ResourceKind::Script]
        );
    }

    #[test]
    fn cap_at_max() {
        let mut html = String::new();
        for i in 0..600 {
            html.push_str(&format!("<img src=\"{i}.png\">"));
        }
        let reqs = scan_resources(&html, BASE, CTX);
        assert_eq!(reqs.len(), MAX_SCAN_REQUESTS);
    }

    #[test]
    fn malformed_input_is_skipped_safely() {
        // A `>` inside a quoted value does not close the tag, and
        // a malformed attribute does not kill the tag's valid `src`.
        let html = r#"<img src="a.png" title="x><img src="b.png">"#;
        let reqs = scan_resources(html, BASE, CTX);
        assert_eq!(urls(&reqs), vec!["https://example.com/dir/a.png"]);
        // An unclosed quote runs to the next `"` — the tokenizer
        // sees ONE tag; the scanner emits exactly what the
        // collector emits for the same input (the URL fails at
        // fetch time, with or without the preload — `resolve_url`
        // is lenient about `<`, `>` and spaces).
        let html = r#"<img src="unclosed.png><img src="after.png">"#;
        let doc = parse_document(html);
        let (collected, _) = collect_resources(&doc.document, BASE, CTX, 800.0, 600.0, 1.0);
        let scanned = scan_resources(html, BASE, CTX);
        assert_eq!(
            collected.iter().map(|r| r.url.clone()).collect::<Vec<_>>(),
            scanned.iter().map(|r| r.url.clone()).collect::<Vec<_>>()
        );
        // EOF inside a tag: nothing.
        assert!(scan_resources(r#"<img src="eof.png""#, BASE, CTX).is_empty());
        // Empty src / missing src: nothing.
        assert!(scan_resources(r#"<img src=""><img><link rel="stylesheet">"#, BASE, CTX).is_empty());
    }

    #[test]
    fn scan_collects_image_inputs() {
        // M56 Tier 2: <input type=image> srcs are preloaded like
        // <img> srcs; other types, missing type and empty src are
        // not. The set must equal the collector's set.
        let html = r#"<input type="image" src="a.png"><input TYPE="IMAGE" src="b.png"><input type="text" src="c.png"><input src="d.png"><input type="image" src=""><img src="a.png">"#;
        let reqs = scan_resources(html, BASE, CTX);
        assert_eq!(
            urls(&reqs),
            vec![
                "https://example.com/dir/a.png",
                "https://example.com/dir/b.png",
            ]
        );
        assert!(reqs.iter().all(|r| r.kind == ResourceKind::Image));
    }

    #[test]
    fn first_duplicate_attribute_wins() {
        let html = r#"<img src="first.png" src="second.png">"#;
        let reqs = scan_resources(html, BASE, CTX);
        assert_eq!(urls(&reqs), vec!["https://example.com/dir/first.png"]);
    }

    #[test]
    fn base_href_is_honored_like_the_collector() {
        // M213 pin flip: <base> applies document-wide.
        let html = r#"<img src="b.png"><base href="https://other.example/sub/"><img src="a.png">"#;
        let reqs = scan_resources(html, BASE, CTX);
        assert_eq!(
            urls(&reqs),
            vec![
                "https://other.example/sub/b.png",
                "https://other.example/sub/a.png"
            ]
        );
    }

    #[test]
    fn scan_matches_collect_on_fixtures() {
        // The load must be IDENTICAL with/without the scanner: the
        // scanner's set must equal the collector's set on every
        // fixture (same URL resolution, same rules). Fixtures avoid
        // `data:` URLs (loader-inline, scanner never emits them)
        // and `javascript:` (recorded as errors, never fetched).
        let fixtures = [
            "<link rel=stylesheet href=a.css><script src=b.js></script><img src=c.png>",
            "<!-- <img src=x.png> --><img src=y.png>",
            "<script>var s='<img src=z.png>';</script><img src=w.png>",
            "<noscript><img src=n.png></noscript><template><img src=t.png></template>",
            "<img src=a.png><img src=a.png><link rel=stylesheet href=a.css>",
            "<script type=module src=m.js></script><script type=importmap src=i.js></script>",
            "<title>t <img src=f.png></title><textarea><img src=g.png></textarea><img src=h.png>",
            "<plaintext><img src=p.png>",
            "<img src='UP.PNG'><IMG SRC=low.png><link REL=stylesheet HREF=case.css>",
            "<img src=/abs.png><img src=../up.png><img src=//cdn.example.com/x.png>",
            // Entity decoding (M46 fix): the DOM attribute value
            // is entity-decoded by the tokenizer, so the scanner
            // must decode too — `&amp;` in query strings is the
            // Wikipedia case (45/50 URLs differed before the fix).
            "<img src=\"a.png?x=1&amp;y=2\">",
            "<img src=\"b.png?x=1&#38;y=2\"><img src=\"c.png?x=1&#x26;y=2\">",
            "<link rel=stylesheet href=\"/w/load.php?lang=en&amp;modules=site.styles&amp;only=styles&amp;skin=vector-2022\">",
            // Encoded `javascript:` is rejected by BOTH (the
            // collector sees the decoded value too).
            "<img src=\"javascript&#58;alert(1)\"><img src=ok.png>",
            // Legacy no-semicolon `&amp` before an alphanumeric
            // stays literal in attribute values (tokenizer rule).
            "<img src=\"d.png?x=1&ampy=2\">",
        ];
        for (idx, html) in fixtures.iter().enumerate() {
            let doc = parse_document(html);
            let (collected, _errors) = collect_resources(&doc.document, BASE, CTX, 800.0, 600.0, 1.0);
            let scanned = scan_resources(html, BASE, CTX);
            let mut a: Vec<(String, ResourceKind)> = collected
                .iter()
                .map(|r| (r.url.clone(), r.kind))
                .collect();
            let mut b: Vec<(String, ResourceKind)> =
                scanned.iter().map(|r| (r.url.clone(), r.kind)).collect();
            // Sort by (url, kind) for a set comparison — the scan
            // and the collector both emit in document order, but
            // the set is the contract.
            a.sort_by_key(|(u, k)| (u.clone(), *k as u8));
            b.sort_by_key(|(u, k)| (u.clone(), *k as u8));
            assert_eq!(a, b, "fixture {idx}: {html}");
        }
    }
}
