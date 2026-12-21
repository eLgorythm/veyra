//! HTML tokenizer: turns a character stream into `Token`s.
//!
//! Hand-written state machine (no regex). Malformed input produces
//! diagnostics, never a panic, and tokenization always terminates.

use std::collections::VecDeque;

use crate::entities::{decode_entities, decode_entities_in_attribute};

/// One lexical unit of an HTML document.
#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Doctype {
        name: String,
        public_id: String,
        system_id: String,
        force_quirks: bool,
    },
    StartTag {
        name: String,
        attributes: Vec<(String, String)>,
        self_closing: bool,
    },
    EndTag {
        name: String,
    },
    Comment(String),
    /// A run of character data (already entity-decoded, except inside
    /// raw-text elements where it is verbatim).
    Character(String),
    /// `<![CDATA[…]]>` section. Only character data in foreign content;
    /// the tree builder turns it into a bogus comment elsewhere.
    /// `terminated` is false when the input ends before `]]>` (the dump
    /// then omits the closing `]]`).
    Cdata { data: String, terminated: bool },
    Eof,
}

/// Elements whose content is raw text (no tags, no entities).
pub fn is_raw_text_element(tag: &str) -> bool {
    matches!(
        tag,
        "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes"
    )
}

/// Elements whose content is RCDATA (no tags, entities decoded).
pub fn is_rcdata_element(tag: &str) -> bool {
    matches!(tag, "title" | "textarea")
}

pub struct Tokenizer {
    input: Vec<char>,
    pos: usize,
    diagnostics: Vec<String>,
    /// Tokens queued behind the current one — raw-text character data
    /// that follows a start tag is produced eagerly and emitted next.
    pending: VecDeque<Token>,
}

impl Tokenizer {
    pub fn new(input: &str) -> Self {
        // NUL bytes are parse errors; replace them up front.
        let mut diagnostics = Vec::new();
        if input.contains('\0') {
            diagnostics.push("NUL byte in input replaced with U+FFFD".to_string());
        }
        // M207 A200-M24: WHATWG input preprocessing — CRLF and
        // lone CR normalize to LF before tokenization.
        let mut normalized: Vec<char> = Vec::with_capacity(input.len());
        let mut chars = input.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    normalized.push('\n');
                }
                '\0' => normalized.push('\u{FFFD}'),
                c => normalized.push(c),
            }
        }
        Tokenizer {
            input: normalized,
            pos: 0,
            diagnostics,
            pending: VecDeque::new(),
        }
    }

    /// Tokenize the whole input assuming HTML context (no foreign
    /// content): a raw-text/RCDATA/`plaintext` start tag switches the
    /// tokenizer even when self-closing (A200-H36: the flag is a parse
    /// error and ignored on HTML elements). The tree builder does NOT
    /// use this; it drives `next_token` + `consume_raw_text_for` so
    /// foreign `<svg><script/>`/`<svg><title>` stay markup.
    pub fn tokenize(mut self) -> (Vec<Token>, Vec<String>) {
        let mut tokens = Vec::new();
        loop {
            let token = self.next_token();
            let done = matches!(token, Token::Eof);
            if let Token::StartTag { name, .. } = &token {
                if name == "plaintext"
                    || is_raw_text_element(name)
                    || is_rcdata_element(name)
                {
                    let name = name.clone();
                    self.consume_raw_text_for(&name);
                }
            }
            tokens.push(token);
            if done {
                break;
            }
        }
        (tokens, self.diagnostics)
    }

    /// Switch to raw-text/RCDATA/plaintext for `tag` (tree-builder
    /// driven, WHATWG tokenizer state switch): queue the character
    /// data up to the matching end tag (or EOF / rest for plaintext)
    /// as the next token. Entities decode only for RCDATA.
    pub fn consume_raw_text_for(&mut self, tag: &str) {
        let text = if tag == "plaintext" {
            let rest: String = self.input[self.pos..].iter().collect();
            self.pos = self.input.len();
            rest
        } else {
            let raw = self.consume_raw_text(tag);
            // M207 A200-M24: a newline immediately after the
            // <textarea> start tag is stripped (HTML spec; same
            // rule as <pre>/<listing>, handled in tree builder
            // text insertion for those).
            let raw = if tag == "textarea" {
                raw.strip_prefix('\n').map(|r| r.to_string()).unwrap_or(raw)
            } else {
                raw
            };
            if is_rcdata_element(tag) {
                decode_entities(&raw)
            } else {
                raw
            }
        };
        if !text.is_empty() {
            self.pending.push_back(Token::Character(text));
        }
    }

    fn peek(&self) -> Option<char> {
        self.input.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.input.get(self.pos + offset).copied()
    }

    fn starts_with_ignore_case(&self, text: &str) -> bool {
        let needle: Vec<char> = text.chars().collect();
        if self.pos + needle.len() > self.input.len() {
            return false;
        }
        self.input[self.pos..self.pos + needle.len()]
            .iter()
            .zip(needle.iter())
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
    }

    pub fn next_token(&mut self) -> Token {
        // Drain queued raw-text character data first.
        if let Some(token) = self.pending.pop_front() {
            return token;
        }
        let Some(ch) = self.peek() else {
            return Token::Eof;
        };
        if ch != '<' {
            return self.consume_text();
        }
        // ch == '<'
        match self.peek_at(1) {
            Some('/') => {
                // End tag, `</>`, or bogus comment.
                match self.peek_at(2) {
                    Some(c) if c.is_ascii_alphabetic() => {
                        self.pos += 2;
                        let (name, _, _) = self.parse_tag_name_and_attrs();
                        Token::EndTag { name }
                    }
                    Some('>') => {
                        self.pos += 3;
                        self.diagnostics.push("stray `</>` ignored".to_string());
                        self.next_token()
                    }
                    Some(_) | None => {
                        self.pos += 2;
                        Token::Comment(self.consume_bogus_comment())
                    }
                }
            }
            Some('!') => {
                if self.starts_with_ignore_case("<!--") {
                    self.pos += 4;
                    Token::Comment(self.consume_comment())
                } else if self.starts_with_ignore_case("<!doctype") {
                    self.pos += 9;
                    self.parse_doctype()
                } else if self.starts_with_ignore_case("<![CDATA[") {
                    self.pos += 9;
                    let (data, terminated) = self.consume_cdata();
                    Token::Cdata { data, terminated }
                } else {
                    self.pos += 2;
                    Token::Comment(self.consume_bogus_comment())
                }
            }
            Some('?') => {
                self.pos += 2;
                Token::Comment(self.consume_bogus_comment())
            }
            Some(c) if c.is_ascii_alphabetic() => {
                self.pos += 1;
                let (name, attrs, self_closing) = self.parse_tag();
                Token::StartTag {
                    name,
                    attributes: attrs,
                    self_closing,
                }
            }
            _ => {
                // Literal '<'.
                self.pos += 1;
                Token::Character("<".to_string())
            }
        }
    }

    fn consume_text(&mut self) -> Token {
        let start = self.pos;
        while let Some(ch) = self.peek() {
            if ch == '<' {
                break;
            }
            self.pos += 1;
        }
        let raw: String = self.input[start..self.pos].iter().collect();
        Token::Character(decode_entities(&raw))
    }

    /// Parse a tag name plus attributes, after `<` (and the name's first
    /// character position). Returns (name, attributes, self_closing).
    fn parse_tag_name_and_attrs(&mut self) -> (String, Vec<(String, String)>, bool) {
        let name = self.parse_tag_name();
        let (attrs, self_closing) = self.parse_attributes();
        (name, attrs, self_closing)
    }

    fn parse_tag(&mut self) -> (String, Vec<(String, String)>, bool) {
        let name = self.parse_tag_name();
        let (attrs, self_closing) = self.parse_attributes();
        (name, attrs, self_closing)
    }

    fn parse_tag_name(&mut self) -> String {
        let start = self.pos;
        while let Some(ch) = self.peek() {
            if ch.is_ascii_whitespace() || ch == '/' || ch == '>' {
                break;
            }
            self.pos += 1;
        }
        self.input[start..self.pos]
            .iter()
            .collect::<String>()
            .to_ascii_lowercase()
    }

    fn parse_attributes(&mut self) -> (Vec<(String, String)>, bool) {
        let mut attrs: Vec<(String, String)> = Vec::new();
        let mut self_closing = false;
        loop {
            // Skip whitespace.
            while matches!(self.peek(), Some(c) if c.is_ascii_whitespace()) {
                self.pos += 1;
            }
            match self.peek() {
                None => {
                    self.diagnostics.push("EOF inside tag".to_string());
                    break;
                }
                Some('>') => {
                    self.pos += 1;
                    break;
                }
                Some('/') => {
                    if self.peek_at(1) == Some('>') {
                        self.pos += 2;
                        self_closing = true;
                        break;
                    }
                    self.diagnostics.push("unexpected `/` in tag".to_string());
                    self.pos += 1;
                }
                Some(_) => {}
            }
            // Attribute name.
            let name_start = self.pos;
            while let Some(ch) = self.peek() {
                if ch.is_ascii_whitespace() || ch == '=' || ch == '/' || ch == '>' {
                    break;
                }
                self.pos += 1;
            }
            if self.pos == name_start {
                // e.g. a stray '=' — skip one char and continue.
                self.diagnostics.push("unexpected character in tag".to_string());
                self.pos += 1;
                continue;
            }
            let name: String = self.input[name_start..self.pos]
                .iter()
                .collect::<String>()
                .to_ascii_lowercase();
            // Optional value.
            while matches!(self.peek(), Some(c) if c.is_ascii_whitespace()) {
                self.pos += 1;
            }
            let mut value = String::new();
            if self.peek() == Some('=') {
                self.pos += 1;
                while matches!(self.peek(), Some(c) if c.is_ascii_whitespace()) {
                    self.pos += 1;
                }
                value = self.parse_attribute_value();
            }
            if attrs.iter().any(|(n, _)| *n == name) {
                self.diagnostics
                    .push(format!("duplicate attribute `{name}` ignored"));
            } else {
                attrs.push((name, value));
            }
        }
        (attrs, self_closing)
    }

    fn parse_attribute_value(&mut self) -> String {
        match self.peek() {
            Some('"') | Some('\'') => {
                let quote = self.peek().unwrap();
                self.pos += 1;
                let start = self.pos;
                while let Some(ch) = self.peek() {
                    if ch == quote {
                        break;
                    }
                    self.pos += 1;
                }
                let raw: String = self.input[start..self.pos].iter().collect();
                if self.peek() == Some(quote) {
                    self.pos += 1;
                } else {
                    self.diagnostics
                        .push("EOF in quoted attribute value".to_string());
                }
                decode_entities_in_attribute(&raw)
            }
            _ => {
                let start = self.pos;
                while let Some(ch) = self.peek() {
                    if ch.is_ascii_whitespace() || ch == '>' {
                        break;
                    }
                    self.pos += 1;
                }
                let raw: String = self.input[start..self.pos].iter().collect();
                decode_entities_in_attribute(&raw)
            }
        }
    }

    /// Consume `<!-- ... -->`. Handles `<!-->`, `<!--->`, `--!>` ends.
    fn consume_comment(&mut self) -> String {
        if self.peek() == Some('>') {
            self.pos += 1;
            return String::new();
        }
        if self.peek() == Some('-') && self.peek_at(1) == Some('>') {
            self.pos += 2;
            return String::new();
        }
        let start = self.pos;
        loop {
            match self.peek() {
                None => {
                    self.diagnostics.push("unterminated comment".to_string());
                    let text: String = self.input[start..self.pos].iter().collect();
                    return text;
                }
                Some('-') => {
                    if self.peek_at(1) == Some('-')
                        && (self.peek_at(2) == Some('>')
                            || (self.peek_at(2) == Some('!')
                                && self.peek_at(3) == Some('>')))
                    {
                        let text: String = self.input[start..self.pos].iter().collect();
                        self.pos += 2;
                        if self.peek() == Some('!') {
                            self.pos += 1;
                        }
                        if self.peek() == Some('>') {
                            self.pos += 1;
                        }
                        return text;
                    }
                    self.pos += 1;
                }
                Some(_) => self.pos += 1,
            }
        }
    }

    /// Bogus comment: everything up to the next `>` (or EOF).
    /// Consume until `]]>` (exclusive). Unterminated sections run to EOF.
    /// Returns `(data, terminated)`.
    fn consume_cdata(&mut self) -> (String, bool) {
        let start = self.pos;
        while self.pos + 2 < self.input.len() {
            if self.input[self.pos] == ']'
                && self.input[self.pos + 1] == ']'
                && self.input[self.pos + 2] == '>'
            {
                let out: String = self.input[start..self.pos].iter().collect();
                self.pos += 3;
                return (out, true);
            }
            self.pos += 1;
        }
        let out: String = self.input[start..].iter().collect();
        self.pos = self.input.len();
        (out, false)
    }

    fn consume_bogus_comment(&mut self) -> String {
        let start = self.pos;
        while let Some(ch) = self.peek() {
            if ch == '>' {
                break;
            }
            self.pos += 1;
        }
        let text: String = self.input[start..self.pos].iter().collect();
        if self.peek() == Some('>') {
            self.pos += 1;
        }
        text
    }

    /// Parse a doctype after `<!doctype` has been consumed.
    fn parse_doctype(&mut self) -> Token {
        while matches!(self.peek(), Some(c) if c.is_ascii_whitespace()) {
            self.pos += 1;
        }
        let name_start = self.pos;
        while let Some(ch) = self.peek() {
            if ch.is_ascii_whitespace() || ch == '>' {
                break;
            }
            self.pos += 1;
        }
        let name: String = self.input[name_start..self.pos]
            .iter()
            .collect::<String>()
            .to_ascii_lowercase();
        // Collect the rest up to '>' and look for PUBLIC / SYSTEM ids.
        let rest_start = self.pos;
        while let Some(ch) = self.peek() {
            if ch == '>' {
                break;
            }
            self.pos += 1;
        }
        let rest: String = self.input[rest_start..self.pos].iter().collect();
        if self.peek() == Some('>') {
            self.pos += 1;
        }
        let (public_id, system_id) = parse_doctype_ids(&rest);
        let force_quirks = name.is_empty()
            || name != "html"
            || public_id.to_ascii_lowercase().contains("html 4")
            || system_id.to_ascii_lowercase().contains("html 4");
        Token::Doctype {
            name,
            public_id,
            system_id,
            force_quirks,
        }
    }

    /// Consume raw text up to the matching `</tag` (exclusive).
    fn consume_raw_text(&mut self, tag: &str) -> String {
        let tag_chars: Vec<char> = tag.chars().collect();
        let start = self.pos;
        let mut i = self.pos;
        // M207 A200-M24: script data escaped states. Inside
        // <!-- ... --> a nested <script> enters the double-escaped
        // state, where </script> only exits double-escape instead
        // of closing the element:
        //   <script><!--<script></script>--></script>
        // is ONE script whose text is the whole middle.
        let is_script = tag == "script";
        let mut escaped = false;
        let mut double_escaped = false;
        let matches_at = |input: &[char], at: usize, word: &str| -> bool {
            let w: Vec<char> = word.chars().collect();
            at + w.len() <= input.len()
                && input[at..at + w.len()]
                    .iter()
                    .zip(w.iter())
                    .all(|(a, b)| a.eq_ignore_ascii_case(b))
        };
        let boundary = |input: &[char], after: usize| -> bool {
            after >= input.len()
                || matches!(
                    input[after],
                    c if c.is_ascii_whitespace() || c == '/' || c == '>'
                )
        };
        while i < self.input.len() {
            if is_script && self.input[i] == '<' {
                if !escaped && matches_at(&self.input, i, "<!--") {
                    escaped = true;
                    i += 4;
                    continue;
                }
                if escaped
                    && !double_escaped
                    && matches_at(&self.input, i, "<script")
                    && boundary(&self.input, i + 7)
                {
                    double_escaped = true;
                    i += 7;
                    continue;
                }
            }
            if is_script && escaped && matches_at(&self.input, i, "-->") {
                escaped = false;
                double_escaped = false;
                i += 3;
                continue;
            }
            if self.input[i] == '<'
                && i + 1 < self.input.len()
                && self.input[i + 1] == '/'
                && i + 2 + tag_chars.len() <= self.input.len()
                && self.input[i + 2..i + 2 + tag_chars.len()]
                    .iter()
                    .zip(tag_chars.iter())
                    .all(|(a, b)| a.eq_ignore_ascii_case(b))
            {
                let after = i + 2 + tag_chars.len();
                if boundary(&self.input, after) {
                    if is_script && double_escaped {
                        // Exits double-escape only; still script text.
                        double_escaped = false;
                        i = after;
                        continue;
                    }
                    let text: String = self.input[start..i].iter().collect();
                    self.pos = i;
                    return text;
                }
            }
            i += 1;
        }
        self.diagnostics
            .push(format!("unterminated raw-text element `<{tag}>`"));
        let text: String = self.input[start..].iter().collect();
        self.pos = self.input.len();
        text
    }
}

/// Extract PUBLIC / SYSTEM identifiers from the doctype remainder.
/// Finds the keywords, then reads quoted strings.
fn parse_doctype_ids(rest: &str) -> (String, String) {
    let upper = rest.to_ascii_uppercase();
    let mut public_id = String::new();
    let mut system_id = String::new();
    let mut quoted: Vec<String> = Vec::new();
    let chars: Vec<char> = rest.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '"' || chars[i] == '\'' {
            let quote = chars[i];
            i += 1;
            let start = i;
            while i < chars.len() && chars[i] != quote {
                i += 1;
            }
            quoted.push(chars[start..i].iter().collect());
        }
        i += 1;
    }
    if upper.contains("PUBLIC") {
        if let Some(first) = quoted.first() {
            public_id = first.clone();
        }
        if let Some(second) = quoted.get(1) {
            system_id = second.clone();
        }
    } else if upper.contains("SYSTEM") {
        if let Some(first) = quoted.first() {
            system_id = first.clone();
        }
    }
    (public_id, system_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(input: &str) -> Vec<Token> {
        // Filter the trailing Eof for readability in assertions.
        let (tokens, _) = Tokenizer::new(input).tokenize();
        tokens
            .into_iter()
            .filter(|t| !matches!(t, Token::Eof))
            .collect()
    }

    #[test]
    fn start_tag_attributes_and_entities() {
        let toks = tokens(r#"<a href="/x?a=1&amp;b=2" title='hi' disabled>text</a>"#);
        assert_eq!(
            toks[0],
            Token::StartTag {
                name: "a".to_string(),
                attributes: vec![
                    ("href".to_string(), "/x?a=1&b=2".to_string()),
                    ("title".to_string(), "hi".to_string()),
                    ("disabled".to_string(), String::new()),
                ],
                self_closing: false,
            }
        );
        assert_eq!(toks[1], Token::Character("text".to_string()));
        assert_eq!(
            toks[2],
            Token::EndTag {
                name: "a".to_string()
            }
        );
    }

    #[test]
    fn raw_text_script_is_verbatim() {
        let toks = tokens("<script>if (a < b) { x(); }</script>after");
        assert_eq!(
            toks[0],
            Token::StartTag {
                name: "script".to_string(),
                attributes: vec![],
                self_closing: false,
            }
        );
        assert_eq!(
            toks[1],
            Token::Character("if (a < b) { x(); }".to_string())
        );
        assert_eq!(
            toks[2],
            Token::EndTag {
                name: "script".to_string()
            }
        );
        assert_eq!(toks[3], Token::Character("after".to_string()));
    }

    #[test]
    fn self_closing_raw_text_still_raw() {
        // A200-H36: `<script/>` does not close an HTML script.
        let toks = tokens("<script/>if (a<b) {}</script>after");
        assert_eq!(toks[1], Token::Character("if (a<b) {}".to_string()));
        assert_eq!(toks[2], Token::EndTag { name: "script".to_string() });
        let toks = tokens("<title/>a<b>&amp;</title>");
        assert_eq!(toks[1], Token::Character("a<b>&".to_string()));
    }

    #[test]
    fn comments_and_doctype() {
        let toks = tokens("<!DOCTYPE html><!-- hi --><p>x</p>");
        assert!(
            matches!(toks[0], Token::Doctype { ref name, force_quirks: false, .. } if name == "html")
        );
        assert_eq!(toks[1], Token::Comment(" hi ".to_string()));
    }
}
