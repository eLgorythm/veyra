//! Response-body decoding with charset handling (M147).
//!
//! ONE helper for every load path that turns bytes into text:
//! documents, module scripts, worker classic scripts,
//! stylesheets, script `src`s, and retained network-log
//! bodies. Precedence, pinned (plan §1.2):
//! BOM (UTF-8) > charset from `Content-Type` > `<meta
//! charset>` / `<meta http-equiv="content-type">` prescan of
//! the first 1024 bytes (text/html documents only) > UTF-8
//! if the bytes are valid UTF-8, else windows-1252.
//!
//! Charset labels: `windows-1252` and `iso-8859-1` (both =
//! the WHATWG windows-1252 table), `utf-8`, `us-ascii`.
//! Unknown label → UTF-8 lossy (documented).
//!
//! Deliberate deviation, recorded: strict WHATWG "getting an
//! encoding" defaults HTML with no charset to windows-1252.
//! Veyra does NOT do that: with no declared charset, valid
//! UTF-8 bytes stay UTF-8, and only clearly-invalid UTF-8
//! falls back to windows-1252. Reason: existing local
//! fixtures and regression pages serve UTF-8 without a
//! charset; the strict default would mojibake them. This
//! matches Lightpanda's stated behaviour ("clearly not UTF-8
//! is decoded as windows-1252") and preserves every existing
//! test.
//!
//! The windows-1252 table is hand-rolled per WHATWG (only
//! bytes 0x80–0x9F differ from Latin-1; the 5 undefined
//! positions map to U+FFFD). `encoding_rs` is NOT in the tree
//! — it is not added for a 27-entry table.

/// The WHATWG windows-1252 mapping for bytes 0x80–0x9F.
/// Undefined positions (0x81, 0x8D, 0x8F, 0x90, 0x9D) are
/// U+FFFD.
const WINDOWS_1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{FFFD}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{FFFD}', '\u{017D}', '\u{FFFD}',
    '\u{FFFD}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{FFFD}', '\u{017E}', '\u{0178}',
];

/// Decode bytes as windows-1252 (bytes 0x00–0x7F and
/// 0xA0–0xFF map to the same code point, as Latin-1).
pub fn decode_windows_1252(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        match b {
            0x80..=0x9F => out.push(WINDOWS_1252_HIGH[(b - 0x80) as usize]),
            _ => out.push(b as char),
        }
    }
    out
}

/// Parse the `charset=...` parameter out of a `Content-Type`
/// header value. The label is lowercased and unquoted;
/// `None` when there is no `charset` parameter. The caller
/// decides what an unknown label means.
pub fn charset_from_content_type(value: &str) -> Option<String> {
    for param in value.split(';').skip(1) {
        let param = param.trim();
        let Some(eq) = param.find('=') else {
            continue;
        };
        // The parameter NAME is case-insensitive (`Charset=`,
        // `CHARSET=`); the label is lowercased below.
        if param[..eq].trim().to_ascii_lowercase() != "charset" {
            continue;
        }
        let mut label = param[eq + 1..].trim();
        // A quoted label: `"windows-1252"`.
        if label.len() >= 2 && label.starts_with('"') && label.ends_with('"') {
            label = &label[1..label.len() - 1];
        }
        let label = label.trim().to_ascii_lowercase();
        if label.is_empty() {
            continue;
        }
        return Some(label);
    }
    None
}

/// Map a charset label to a decoder. Returns `None` for an
/// unknown label (the caller falls through to the UTF-8 /
/// windows-1252 fallback, per the pinned rule).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Charset {
    Utf8,
    Windows1252,
}

fn charset_from_label(label: &str) -> Option<Charset> {
    match label {
        "utf-8" | "us-ascii" => Some(Charset::Utf8),
        "windows-1252" | "iso-8859-1" => Some(Charset::Windows1252),
        _ => None,
    }
}

/// Scan the first 1024 bytes for a `<meta charset=...>` (or
/// `<meta http-equiv="content-type" content="...;
/// charset=...">`) declaration. ASCII case-insensitive; the
/// label is the run of `[A-Za-z0-9._-]` after `charset=`
/// (an optional quote is skipped). Returns the raw label, or
/// `None` when no declaration is found.
fn sniff_meta_charset(bytes: &[u8]) -> Option<String> {
    let head = &bytes[..bytes.len().min(1024)];
    // Lowercased ASCII copy for the search (bytes are ASCII
    // here by construction — the meta tag itself is ASCII).
    let lower: Vec<u8> = head
        .iter()
        .map(|b| b.to_ascii_lowercase())
        .collect();
    let needle = b"charset=";
    let mut i = 0;
    while i + needle.len() <= lower.len() {
        if &lower[i..i + needle.len()] == needle {
            let mut j = i + needle.len();
            // Skip whitespace / quote.
            while j < lower.len() && (lower[j] == b' ' || lower[j] == b'\t' || lower[j] == b'"' || lower[j] == b'\'') {
                j += 1;
            }
            let start = j;
            while j < lower.len()
                && (lower[j].is_ascii_alphanumeric()
                    || lower[j] == b'-'
                    || lower[j] == b'_'
                    || lower[j] == b'.')
            {
                j += 1;
            }
            if j > start {
                return Some(String::from_utf8_lossy(&lower[start..j]).into_owned());
            }
            return None;
        }
        i += 1;
    }
    None
}

/// Decode a response body per the pinned precedence.
/// `content_type` is the full `Content-Type` header value
/// (or `None`); `sniff_html_meta` enables the `<meta
/// charset>` prescan (text/html documents only — pass
/// `false` for scripts, stylesheets, and retained bodies).
pub fn decode_body(bytes: &[u8], content_type: Option<&str>, sniff_html_meta: bool) -> String {
    // 1. UTF-8 BOM wins over everything (and is stripped).
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&bytes[3..]).into_owned();
    }
    // 2. Charset from Content-Type. A DECLARED label
    // decides the decode even when it is unknown — unknown
    // → UTF-8 lossy (pinned rule), NOT the step-4 fallback.
    if let Some(ct) = content_type {
        if let Some(label) = charset_from_content_type(ct) {
            return match charset_from_label(&label) {
                Some(Charset::Utf8) | None => {
                    String::from_utf8_lossy(bytes).into_owned()
                }
                Some(Charset::Windows1252) => decode_windows_1252(bytes),
            };
        }
    }
    // 3. `<meta charset>` prescan (HTML documents only).
    // Same rule: a declared meta label decides, unknown →
    // UTF-8 lossy.
    if sniff_html_meta {
        if let Some(label) = sniff_meta_charset(bytes) {
            return match charset_from_label(&label) {
                Some(Charset::Utf8) | None => {
                    String::from_utf8_lossy(bytes).into_owned()
                }
                Some(Charset::Windows1252) => decode_windows_1252(bytes),
            };
        }
    }
    // 4. Valid UTF-8 stays UTF-8; clearly-invalid UTF-8
    // falls back to windows-1252 (the documented deviation
    // from strict WHATWG).
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => decode_windows_1252(bytes),
    }
}

/// True iff a MIME essence is textual (a body worth decoding
/// instead of base64-encoding in `Network.getResponseBody`).
pub fn is_text_mime(mime: &str) -> bool {
    let mime = mime.trim().to_ascii_lowercase();
    mime.starts_with("text/")
        || matches!(
            mime.as_str(),
            "application/javascript"
                | "application/json"
                | "application/xml"
                | "application/xhtml+xml"
        )
        || mime.ends_with("+json")
        || mime.ends_with("+xml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_1252_table() {
        // 0x80 €, 0x82 ‚, 0x93 “, 0x94 ”, 0x96 –, 0x99 ™.
        assert_eq!(decode_windows_1252(&[0x80]), "\u{20AC}");
        assert_eq!(decode_windows_1252(&[0x82]), "\u{201A}");
        assert_eq!(decode_windows_1252(&[0x93]), "\u{201C}");
        assert_eq!(decode_windows_1252(&[0x94]), "\u{201D}");
        assert_eq!(decode_windows_1252(&[0x96]), "\u{2013}");
        assert_eq!(decode_windows_1252(&[0x99]), "\u{2122}");
        // The 5 undefined positions map to U+FFFD.
        for b in [0x81u8, 0x8D, 0x8F, 0x90, 0x9D] {
            assert_eq!(decode_windows_1252(&[b]), "\u{FFFD}");
        }
        // ASCII + Latin-1 identity.
        assert_eq!(decode_windows_1252(b"caf\xe9"), "café");
        assert_eq!(decode_windows_1252(&[0xA0]), "\u{A0}");
        assert_eq!(decode_windows_1252(&[0xFF]), "\u{FF}");
    }

    #[test]
    fn charset_param_parsing() {
        assert_eq!(
            charset_from_content_type("text/html; charset=windows-1252"),
            Some("windows-1252".to_string())
        );
        assert_eq!(
            charset_from_content_type("text/html; Charset=\"ISO-8859-1\""),
            Some("iso-8859-1".to_string())
        );
        assert_eq!(
            charset_from_content_type("text/html"),
            None
        );
        assert_eq!(
            charset_from_content_type("text/html; charset="),
            None
        );
    }

    #[test]
    fn precedence() {
        let latin1 = "café".as_bytes();
        let latin1_bytes = &[b'c', b'a', b'f', 0xE9];
        let _ = latin1;
        // Header charset wins.
        assert_eq!(
            decode_body(latin1_bytes, Some("text/html; charset=windows-1252"), false),
            "café"
        );
        assert_eq!(
            decode_body(latin1_bytes, Some("text/html; charset=iso-8859-1"), false),
            "café"
        );
        // No charset + invalid UTF-8 → windows-1252.
        assert_eq!(decode_body(latin1_bytes, None, false), "café");
        assert_eq!(
            decode_body(latin1_bytes, Some("text/html"), false),
            "café"
        );
        // No charset + valid UTF-8 → UTF-8 preserved.
        let utf8 = "café".as_bytes();
        assert_eq!(decode_body(utf8, None, false), "café");
        assert_eq!(decode_body(utf8, Some("text/html"), false), "café");
        // Unknown label → UTF-8 lossy (the 0xE9 byte becomes U+FFFD).
        assert_eq!(
            decode_body(latin1_bytes, Some("text/html; charset=x-weird"), false),
            "caf\u{FFFD}"
        );
        // BOM wins over a conflicting charset label.
        let mut bom_utf8 = vec![0xEF, 0xBB, 0xBF];
        bom_utf8.extend_from_slice(utf8);
        assert_eq!(
            decode_body(&bom_utf8, Some("text/html; charset=windows-1252"), false),
            "café"
        );
        // Meta charset (no header charset).
        let meta = b"<html><head><meta charset=windows-1252></head><body>caf\xe9</body></html>";
        assert_eq!(
            decode_body(meta, Some("text/html"), true).contains("café"),
            true
        );
        // Meta is NOT sniffed when disabled (scripts etc.):
        // a `<meta charset=utf-8>` over latin-1 bytes decodes
        // lossy with sniff ON, but falls back to windows-1252
        // (and reads "café") with sniff OFF.
        let meta_utf8 = b"<html><head><meta charset=utf-8></head><body>caf\xe9</body></html>";
        assert_eq!(
            decode_body(meta_utf8, Some("text/html"), true).contains("café"),
            false
        );
        assert_eq!(
            decode_body(meta_utf8, Some("text/html"), false).contains("café"),
            true
        );
        // http-equiv form.
        let meta2 = b"<html><head><meta http-equiv=\"content-type\" content=\"text/html; charset=windows-1252\"></head><body>caf\xe9</body></html>";
        assert!(decode_body(meta2, Some("text/html"), true).contains("café"));
    }

    #[test]
    fn text_mime() {
        assert!(is_text_mime("text/html"));
        assert!(is_text_mime("text/javascript"));
        assert!(is_text_mime("application/json"));
        assert!(is_text_mime("image/svg+xml"));
        assert!(!is_text_mime("image/png"));
        assert!(!is_text_mime("application/octet-stream"));
        assert!(!is_text_mime(""));
    }
}
