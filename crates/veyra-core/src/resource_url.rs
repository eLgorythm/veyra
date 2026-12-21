//! M213: document base URL (`<base href>`) + `srcset` candidate
//! selection — the shared resolution rules every consumer
//! (loader collection, dynamic-load scan, paint lookup, JS
//! reflected URLs) must agree on, so a resource is fetched,
//! painted, and reported under ONE absolute URL.

use veyra_dom::{descendants_inclusive, Document, NodeRef};

use crate::url::parse_url;

/// The document base URL: the first `<base href>` in tree order
/// resolved against the document URL (HTML "document base URL"),
/// or the document URL itself when there is no usable `<base>`.
/// A `<base>` with an empty or unresolvable `href` is skipped
/// (the next one is NOT consulted per spec once a base element
/// with href exists — but an unparseable href falls back to the
/// document URL, matching browser behaviour for garbage bases).
pub fn document_base_url(doc: &Document, doc_url: &str) -> String {
    document_base_url_from_root(&doc.root, doc_url)
}

/// Root-node form of [`document_base_url`] for callers that hold
/// only the document root (JS host state, paint).
pub fn document_base_url_from_root(root: &NodeRef, doc_url: &str) -> String {
    for node in descendants_inclusive(root) {
        let borrowed = node.borrow();
        if !borrowed.is_element() {
            continue;
        }
        if borrowed
            .tag_name()
            .is_some_and(|t| t.eq_ignore_ascii_case("base"))
        {
            if let Some(href) = borrowed.get_attribute("href") {
                let href = href.trim();
                if href.is_empty() {
                    return doc_url.to_string();
                }
                if let Ok(base) = parse_url(doc_url) {
                    if let Ok(resolved) = base.resolve(href) {
                        return resolved.to_display();
                    }
                } else if let Ok(abs) = parse_url(href) {
                    return abs.to_display();
                }
                return doc_url.to_string();
            }
        }
    }
    doc_url.to_string()
}

/// One `srcset` candidate: URL + descriptor (`w` width or `x`
/// density; bare URL = 1x).
#[derive(Debug, Clone, PartialEq)]
pub struct SrcsetCandidate {
    pub url: String,
    pub width: Option<f32>,
    pub density: Option<f32>,
}

/// Parse a `srcset` attribute (HTML "parse a srcset attribute",
/// simplified): comma-separated candidates, each a URL token
/// followed by optional `Nw` / `Nx` descriptors. URLs containing
/// commas (`data:`) survive because the URL token runs to
/// whitespace, and trailing commas on a bare URL are stripped.
/// Candidates with invalid descriptors are dropped.
pub fn parse_srcset(srcset: &str) -> Vec<SrcsetCandidate> {
    let mut out = Vec::new();
    let bytes = srcset.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        // Skip separators (whitespace + commas).
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        // URL token: to whitespace.
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut url = &srcset[start..i];
        // Bare URL ending in commas: candidate ends here.
        let trailing_commas = url.len() - url.trim_end_matches(',').len();
        if trailing_commas > 0 {
            url = url.trim_end_matches(',');
            if !url.is_empty() {
                out.push(SrcsetCandidate {
                    url: url.to_string(),
                    width: None,
                    density: None,
                });
            }
            continue;
        }
        // Descriptors until comma / end.
        let mut width = None;
        let mut density = None;
        let mut valid = true;
        loop {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() || bytes[i] == b',' {
                break;
            }
            let dstart = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b',' {
                i += 1;
            }
            let desc = &srcset[dstart..i];
            if let Some(w) = desc.strip_suffix('w') {
                match w.parse::<f32>() {
                    Ok(v) if v > 0.0 && width.is_none() && density.is_none() => width = Some(v),
                    _ => valid = false,
                }
            } else if let Some(x) = desc.strip_suffix('x') {
                match x.parse::<f32>() {
                    Ok(v) if v > 0.0 && width.is_none() && density.is_none() => density = Some(v),
                    _ => valid = false,
                }
            } else if desc.ends_with('h') {
                // Height descriptor: only valid alongside w;
                // accepted and ignored for selection.
                if width.is_none() {
                    valid = false;
                }
            } else {
                valid = false;
            }
        }
        if valid && !url.is_empty() {
            out.push(SrcsetCandidate {
                url: url.to_string(),
                width,
                density,
            });
        }
    }
    out
}

/// Evaluate a `sizes` attribute to a source size in CSS px.
/// Supports comma-separated `(media) length` entries with
/// `(max-width: Npx)` / `(min-width: Npx)` conditions and
/// `px` / `vw` / `em` / `rem` lengths; anything unrecognized
/// falls through to the next entry, finally `100vw`.
pub fn source_size_px(sizes: Option<&str>, viewport_width: f32) -> f32 {
    let vw = if viewport_width > 0.0 {
        viewport_width
    } else {
        800.0
    };
    let Some(sizes) = sizes else { return vw };
    for entry in split_top_level_commas(sizes) {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        if let Some(rest) = entry.strip_prefix('(') {
            let Some(close) = rest.find(')') else {
                continue;
            };
            let cond = rest[..close].trim().to_ascii_lowercase();
            let length = rest[close + 1..].trim();
            let applies = if let Some(v) = cond.strip_prefix("max-width:") {
                parse_px(v.trim()).is_some_and(|n| vw <= n)
            } else if let Some(v) = cond.strip_prefix("min-width:") {
                parse_px(v.trim()).is_some_and(|n| vw >= n)
            } else {
                false
            };
            if applies {
                if let Some(px) = parse_length_px(length, vw) {
                    return px;
                }
            }
        } else if let Some(px) = parse_length_px(entry, vw) {
            return px;
        }
    }
    vw
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

fn parse_px(s: &str) -> Option<f32> {
    s.strip_suffix("px")?.trim().parse().ok()
}

fn parse_length_px(s: &str, viewport_width: f32) -> Option<f32> {
    let s = s.trim().to_ascii_lowercase();
    if let Some(v) = s.strip_suffix("px") {
        v.trim().parse().ok()
    } else if let Some(v) = s.strip_suffix("vw") {
        v.trim().parse::<f32>().ok().map(|n| n * viewport_width / 100.0)
    } else if let Some(v) = s.strip_suffix("rem") {
        v.trim().parse::<f32>().ok().map(|n| n * 16.0)
    } else if let Some(v) = s.strip_suffix("em") {
        v.trim().parse::<f32>().ok().map(|n| n * 16.0)
    } else {
        None
    }
}

/// Choose the `srcset` candidate a browser would load at this
/// viewport / DPR: width descriptors pick the smallest candidate
/// covering `source_size * dpr` (else the largest); density
/// descriptors pick the smallest density >= dpr (else largest).
/// Returns the raw (unresolved) URL.
pub fn choose_srcset_candidate(
    srcset: &str,
    sizes: Option<&str>,
    viewport_width: f32,
    dpr: f32,
) -> Option<String> {
    let candidates = parse_srcset(srcset);
    if candidates.is_empty() {
        return None;
    }
    let dpr = if dpr > 0.0 { dpr } else { 1.0 };
    if candidates.iter().any(|c| c.width.is_some()) {
        let need = source_size_px(sizes, viewport_width) * dpr;
        let mut best: Option<&SrcsetCandidate> = None;
        for c in candidates.iter().filter(|c| c.width.is_some()) {
            let w = c.width.unwrap();
            match best {
                None => best = Some(c),
                Some(b) => {
                    let bw = b.width.unwrap();
                    if (bw < need && w > bw) || (w >= need && w < bw) {
                        best = Some(c);
                    }
                }
            }
        }
        return best.map(|c| c.url.clone());
    }
    let mut best: Option<&SrcsetCandidate> = None;
    for c in &candidates {
        let d = c.density.unwrap_or(1.0);
        match best {
            None => best = Some(c),
            Some(b) => {
                let bd = b.density.unwrap_or(1.0);
                if (bd < dpr && d > bd) || (d >= dpr && d < bd) {
                    best = Some(c);
                }
            }
        }
    }
    best.map(|c| c.url.clone())
}

/// The raw URL an `<img>` actually loads: the chosen `srcset`
/// candidate when `srcset` yields one, else `src`.
pub fn img_source_url(
    src: Option<&str>,
    srcset: Option<&str>,
    sizes: Option<&str>,
    viewport_width: f32,
) -> Option<String> {
    img_source_url_dpr(src, srcset, sizes, viewport_width, 1.0)
}

/// M215: DPR-aware form — srcset selection honors the real
/// (possibly emulated) device pixel ratio.
pub fn img_source_url_dpr(
    src: Option<&str>,
    srcset: Option<&str>,
    sizes: Option<&str>,
    viewport_width: f32,
    dpr: f32,
) -> Option<String> {
    if let Some(srcset) = srcset {
        if let Some(chosen) = choose_srcset_candidate(srcset, sizes, viewport_width, dpr) {
            return Some(chosen);
        }
    }
    src.filter(|s| !s.trim().is_empty()).map(|s| s.to_string())
}

/// M215: image MIME types the decoder can actually render;
/// a `<source type>` outside this set is skipped (spec:
/// unsupported type → next source), never fetched blindly.
pub fn supported_image_type(type_attr: &str) -> bool {
    let mime = type_attr.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    matches!(mime.as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
        | "image/svg+xml" | "image/bmp" | "image/x-icon"
        | "image/vnd.microsoft.icon" | "image/avif")
}

/// M215: the raw URL an `<img>` element loads, honoring a
/// `<picture>` parent: preceding `<source>` siblings are
/// tried in tree order (first with a parseable srcset, a
/// matching `media`, and a supported/absent `type` wins;
/// its `sizes` else the img's). `media_eval` is supplied by
/// the caller (veyra-css lives above core). Falls back to
/// the img's own srcset/src at `dpr`.
pub fn img_element_source_url(
    node: &NodeRef,
    viewport_width: f32,
    dpr: f32,
    media_eval: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let (src, srcset, sizes) = {
        let b = node.borrow();
        (
            b.get_attribute("src").map(|v| v.to_string()),
            b.get_attribute("srcset").map(|v| v.to_string()),
            b.get_attribute("sizes").map(|v| v.to_string()),
        )
    };
    let parent = node.borrow().parent.as_ref().and_then(|w| w.upgrade());
    if let Some(parent) = parent {
        let is_picture = parent.borrow().tag_name()
            .is_some_and(|t| t.eq_ignore_ascii_case("picture"));
        if is_picture {
            let children = parent.borrow().children.clone();
            for child in &children {
                if std::rc::Rc::ptr_eq(child, node) { break; }
                let (tag, s_srcset, s_sizes, s_media, s_type) = {
                    let b = child.borrow();
                    (b.tag_name().map(|t| t.to_ascii_lowercase()),
                     b.get_attribute("srcset").map(|v| v.to_string()),
                     b.get_attribute("sizes").map(|v| v.to_string()),
                     b.get_attribute("media").map(|v| v.to_string()),
                     b.get_attribute("type").map(|v| v.to_string()))
                };
                if tag.as_deref() != Some("source") { continue; }
                let Some(s_srcset) = s_srcset.filter(|v| !v.trim().is_empty()) else { continue };
                if let Some(t) = &s_type {
                    if !t.trim().is_empty() && !supported_image_type(t) { continue; }
                }
                if let Some(m) = &s_media {
                    if !m.trim().is_empty() && !media_eval(m) { continue; }
                }
                let eff_sizes = s_sizes.as_deref().or(sizes.as_deref());
                if let Some(chosen) = choose_srcset_candidate(&s_srcset, eff_sizes, viewport_width, dpr) {
                    return Some(chosen);
                }
            }
        }
    }
    img_source_url_dpr(src.as_deref(), srcset.as_deref(), sizes.as_deref(), viewport_width, dpr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srcset_density_choice() {
        let s = "a.png 1x, b.png 2x, c.png 3x";
        assert_eq!(choose_srcset_candidate(s, None, 800.0, 1.0).unwrap(), "a.png");
        assert_eq!(choose_srcset_candidate(s, None, 800.0, 2.0).unwrap(), "b.png");
        assert_eq!(choose_srcset_candidate(s, None, 800.0, 4.0).unwrap(), "c.png");
    }

    #[test]
    fn srcset_width_and_sizes() {
        let s = "s.png 400w, m.png 800w, l.png 1600w";
        assert_eq!(choose_srcset_candidate(s, None, 800.0, 1.0).unwrap(), "m.png");
        assert_eq!(
            choose_srcset_candidate(s, Some("(max-width: 600px) 100vw, 400px"), 500.0, 1.0)
                .unwrap(),
            "m.png"
        );
        assert_eq!(
            choose_srcset_candidate(s, Some("(max-width: 600px) 100vw, 400px"), 1200.0, 1.0)
                .unwrap(),
            "s.png"
        );
    }

    #[test]
    fn srcset_data_url_and_bare() {
        let c = parse_srcset("data:image/png;base64,iVBORw0KGgo= 2x, plain.png,");
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].density, Some(2.0));
        assert_eq!(c[1].url, "plain.png");
    }

    #[test]
    fn base_url_resolution() {
        let doc = veyra_html::parse_document(
            "<html><head><base href=\"/sub/\"></head><body></body></html>",
        );
        assert_eq!(
            document_base_url(&doc.document, "http://example.com/dir/page.html"),
            "http://example.com/sub/"
        );
        let doc2 = veyra_html::parse_document("<html><body></body></html>");
        assert_eq!(
            document_base_url(&doc2.document, "http://example.com/dir/page.html"),
            "http://example.com/dir/page.html"
        );
    }

    #[test]
    fn picture_source_selection() {
        let html = "<picture><source type='image/jxl' srcset='j.jxl'><source media='(max-width: 600px)' srcset='small.png 1x, small2.png 2x'><source srcset='big.png'><img src='fallback.png'></picture>";
        let doc = veyra_html::parse_document(html).document;
        let img = descendants_inclusive(&doc.root).into_iter()
            .find(|n| n.borrow().tag_name() == Some("img")).unwrap();
        let narrow = |m: &str| m.contains("max-width");
        assert_eq!(img_element_source_url(&img, 500.0, 2.0, &narrow).unwrap(), "small2.png");
        assert_eq!(img_element_source_url(&img, 1200.0, 1.0, &|_| false).unwrap(), "big.png");
        assert!(supported_image_type("image/png; charset=x"));
        assert!(!supported_image_type("image/jxl"));
    }
}
