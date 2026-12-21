//! HTML character references (`&amp;`, `&#65;`, `&#x41;`, `&NotEqualTilde;`, …).
//!
//! Full WHATWG named-reference table (see `entities_table.rs`, generated
//! from Python's `html.entities.html5`, the same data as
//! https://html.spec.whatwg.org/entities.json) plus decimal/hex numeric
//! references. Unknown references are left as-is.
//!
//! Matching follows the WHATWG named-reference algorithm: consume the
//! longest alphanumeric run, then try progressively shorter prefixes
//! (e.g. `&notit;` decodes `&not` → `¬`, leaving `it;` literal).
//! Legacy references without a semicolon decode in text, but in
//! attribute values they stay literal when followed by `=` or an
//! alphanumeric (the historical attribute quirk).

use crate::entities_table::{NAMED_LEGACY, NAMED_SEMI};

fn lookup(table: &'static [(&'static str, &'static str)], name: &str) -> Option<&'static str> {
    table
        .binary_search_by(|(n, _)| n.as_bytes().cmp(name.as_bytes()))
        .ok()
        .map(|i| table[i].1)
}

/// Decode one reference starting at `chars[pos] == '&'`.
/// Returns `(decoded_text, chars_consumed)` or `None` when this is not a
/// reference we recognise (the caller then emits a literal `&`).
/// `in_attribute` selects the legacy no-semicolon quirk.
fn decode_one(chars: &[char], pos: usize, in_attribute: bool) -> Option<(String, usize)> {
    debug_assert_eq!(chars[pos], '&');
    let mut i = pos + 1;
    if i >= chars.len() {
        return None;
    }
    if chars[i] == '#' {
        i += 1;
        let hex = i < chars.len() && (chars[i] == 'x' || chars[i] == 'X');
        if hex {
            i += 1;
        }
        let start = i;
        // Decimal references consume ASCII digits only; hex references
        // consume hex digits. (Consuming `B` in `&#41BAR` as a hex
        // digit would make the whole reference unparseable.)
        while i < chars.len()
            && if hex {
                chars[i].is_ascii_hexdigit()
            } else {
                chars[i].is_ascii_digit()
            }
        {
            i += 1;
        }
        if i == start {
            return None;
        }
        let digits: String = chars[start..i].iter().collect();
        // M207 A200-M24: an overflowing numeric reference is
        // U+FFFD (WHATWG), not literal text. Saturate above
        // U+10FFFF instead of failing the parse.
        let radix = if hex { 16 } else { 10 };
        let mut value: u32 = 0;
        for d in digits.chars() {
            let digit = d.to_digit(radix).unwrap_or(0);
            value = value
                .saturating_mul(radix)
                .saturating_add(digit)
                .min(0x11_0000);
        }
        // Consume a trailing semicolon when present.
        if i < chars.len() && chars[i] == ';' {
            i += 1;
        }
        // 0x00 and surrogates are parse errors → replacement character.
        // C1 controls 0x80–0x9F map to Windows-1252 characters (WHATWG
        // numeric character reference end state); 0x81, 0x8D, 0x8F,
        // 0x90, 0x9D have no mapping and stay as-is.
        let ch = match value {
            0 | 0xD800..=0xDFFF => '\u{FFFD}',
            0x80 => '\u{20AC}',
            0x82 => '\u{201A}',
            0x83 => '\u{0192}',
            0x84 => '\u{201E}',
            0x85 => '\u{2026}',
            0x86 => '\u{2020}',
            0x87 => '\u{2021}',
            0x88 => '\u{02C6}',
            0x89 => '\u{2030}',
            0x8A => '\u{0160}',
            0x8B => '\u{2039}',
            0x8C => '\u{0152}',
            0x8E => '\u{017D}',
            0x91 => '\u{2018}',
            0x92 => '\u{2019}',
            0x93 => '\u{201C}',
            0x94 => '\u{201D}',
            0x95 => '\u{2022}',
            0x96 => '\u{2013}',
            0x97 => '\u{2014}',
            0x98 => '\u{02DC}',
            0x99 => '\u{2122}',
            0x9A => '\u{0161}',
            0x9B => '\u{203A}',
            0x9C => '\u{0153}',
            0x9E => '\u{017E}',
            0x9F => '\u{0178}',
            _ => char::from_u32(value).unwrap_or('\u{FFFD}'),
        };
        return Some((ch.to_string(), i - pos));
    }
    // Named reference: longest alphanumeric run, then longest matching
    // prefix (shortest-prefix fallback handles `&notit;` → `¬it;`).
    let start = i;
    while i < chars.len() && chars[i].is_ascii_alphanumeric() {
        i += 1;
    }
    if i == start {
        return None;
    }
    let has_semi = i < chars.len() && chars[i] == ';';
    let run: String = chars[start..i].iter().collect();
    // Try prefixes from longest to shortest. A semicolon is consumed
    // only when it directly follows the matched prefix (i.e. the
    // prefix is the whole run); otherwise the match is the legacy
    // no-semicolon form and the rest stays literal (`&notit;` → `¬it;`).
    for len in (1..=run.len()).rev() {
        let prefix = &run[..len];
        if len == run.len() && has_semi {
            if let Some(rep) = lookup(NAMED_SEMI, prefix) {
                return Some((rep.to_string(), 1 + len + 1));
            }
        }
        if let Some(rep) = lookup(NAMED_LEGACY, prefix) {
            // Attribute quirk: literal when the next character (after
            // the matched prefix) is `=` or alphanumeric.
            let next = chars.get(start + len);
            if in_attribute
                && (next == Some(&'=')
                    || next.map(|c| c.is_ascii_alphanumeric()).unwrap_or(false))
            {
                return None;
            }
            return Some((rep.to_string(), 1 + len));
        }
    }
    None
}

fn decode_with(input: &str, in_attribute: bool) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '&' {
            if let Some((decoded, consumed)) = decode_one(&chars, i, in_attribute) {
                out.push_str(&decoded);
                i += consumed;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Decode all character references in text content.
pub fn decode_entities(input: &str) -> String {
    decode_with(input, false)
}

/// Decode all character references in an attribute value (legacy
/// no-semicolon references stay literal before `=` / alphanumerics).
pub fn decode_entities_in_attribute(input: &str) -> String {
    decode_with(input, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_numeric_and_unknown() {
        assert_eq!(decode_entities("a &amp; b"), "a & b");
        assert_eq!(decode_entities("&lt;tag&gt;"), "<tag>");
        assert_eq!(decode_entities("&#65;&#x42;"), "AB");
        assert_eq!(decode_entities("&nbsp;x"), "\u{00A0}x");
        assert_eq!(decode_entities("&nosuchref;"), "&nosuchref;");
        assert_eq!(decode_entities("&#0;"), "\u{FFFD}");
        assert_eq!(decode_entities("fish &amp chips"), "fish & chips");
    }

    #[test]
    fn full_table_and_prefix_fallback() {
        // Multi-code-point replacement.
        assert_eq!(decode_entities("&NotEqualTilde;"), "\u{2242}\u{0338}");
        assert_eq!(decode_entities("&fjlig;"), "fj");
        // Longest-prefix fallback: `&notit;` → `¬` + `it;`.
        assert_eq!(decode_entities("&notit;"), "\u{00AC}it;");
        // `&notin;` is a real entity (∉), not a fallback.
        assert_eq!(decode_entities("&notin;"), "\u{2209}");
        // Legacy no-semicolon form in text.
        assert_eq!(decode_entities("&copy 2024"), "© 2024");
        assert_eq!(decode_entities("&ampx"), "&x");
        // Attribute quirk: legacy ref before `=` / alphanumeric stays literal.
        assert_eq!(decode_entities_in_attribute("a&ampx=b"), "a&ampx=b");
        assert_eq!(decode_entities_in_attribute("a&amp=b"), "a&amp=b");
        assert_eq!(decode_entities_in_attribute("a&amp;"), "a&");
    }
}
