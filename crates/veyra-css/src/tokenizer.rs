//! CSS Syntax Level 3 tokenizer (hand-written, zero-dependency).
//!
//! `Tokenizer::next_token` never panics on malformed input: bad strings,
//! bad URLs, unterminated comments/strings and invalid escapes are all
//! recovered per spec (invalid code points become U+FFFD).

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Ident(String),
    Function(String),
    AtKeyword(String),
    Hash { value: String, is_id: bool },
    Str(String),
    BadString,
    Url(String),
    BadUrl,
    Number { value: f64, repr: String },
    Percentage { value: f64 },
    Dimension { value: f64, unit: String },
    Whitespace,
    Comment(String),
    Delim(char),
    Colon,
    Semicolon,
    Comma,
    LBracket,
    RBracket,
    LParen,
    RParen,
    LBrace,
    RBrace,
    Cdo,
    Cdc,
    Eof,
}

pub const REPLACEMENT: char = '\u{FFFD}';

fn is_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{000C}')
}
fn is_digit(c: char) -> bool {
    c.is_ascii_digit()
}
fn is_hex(c: char) -> bool {
    c.is_ascii_hexdigit()
}
fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || (c as u32) >= 0x80
}
fn is_name_char(c: char) -> bool {
    is_name_start(c) || is_digit(c) || c == '-'
}
fn is_newline(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{000C}')
}

/// Serialize tokens back to CSS text (used for at-rule preludes and
/// declaration raw values). Whitespace between tokens is preserved
/// where a `Whitespace` token exists; `Comment` serializes to nothing.
pub fn tokens_to_css(tokens: &[Token]) -> String {
    let mut out = String::new();
    for t in tokens {
        match t {
            Token::Ident(s) => out.push_str(s),
            Token::Function(s) => { out.push_str(s); out.push('('); }
            Token::AtKeyword(s) => { out.push('@'); out.push_str(s); }
            Token::Hash { value, .. } => { out.push('#'); out.push_str(value); }
            Token::Str(s) => { out.push('"'); out.push_str(&s.replace('"', "\\\"")); out.push('"'); }
            Token::BadString => {}
            Token::Url(s) => { out.push_str("url(\""); out.push_str(s); out.push_str("\")"); }
            Token::BadUrl => out.push_str("url()"),
            Token::Number { repr, .. } => out.push_str(repr),
            Token::Percentage { value } => { out.push_str(&format_num(*value)); out.push('%'); }
            Token::Dimension { value, unit } => { out.push_str(&format_num(*value)); out.push_str(unit); }
            Token::Whitespace => out.push(' '),
            Token::Comment(_) => {}
            Token::Delim(c) => out.push(*c),
            Token::Colon => out.push(':'),
            Token::Semicolon => out.push(';'),
            Token::Comma => out.push(','),
            Token::LBracket => out.push('['),
            Token::RBracket => out.push(']'),
            Token::LParen => out.push('('),
            Token::RParen => out.push(')'),
            Token::LBrace => out.push('{'),
            Token::RBrace => out.push('}'),
            Token::Cdo => out.push_str("<!--"),
            Token::Cdc => out.push_str("-->"),
            Token::Eof => {}
        }
    }
    out
}

pub fn format_num(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

pub struct Tokenizer<'a> {
    chars: Vec<char>,
    pos: usize,
    _input: &'a str,
}

impl<'a> Tokenizer<'a> {
    pub fn new(input: &'a str) -> Self {
        Tokenizer { chars: input.chars().collect(), pos: 0, _input: input }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }
    fn peek_at(&self, n: usize) -> Option<char> {
        self.chars.get(self.pos + n).copied()
    }
    fn next_char(&mut self) -> Option<char> {
        let c = self.peek();
        if c.is_some() { self.pos += 1; }
        c
    }
    fn starts_with(&self, s: &str) -> bool {
        let want: Vec<char> = s.chars().collect();
        self.chars[self.pos..].iter().take(want.len()).copied().collect::<Vec<_>>() == want
    }

    /// Is the char at `pos+n` a valid escape start (`\` not followed by newline)?
    fn is_valid_escape_at(&self, n: usize) -> bool {
        self.peek_at(n) == Some('\\') && !matches!(self.peek_at(n + 1), Some(c) if is_newline(c))
    }

    /// Would an ident start at `pos`? (spec §4.3.8)
    fn would_start_ident(&self) -> bool {
        match self.peek() {
            Some('-') => match self.peek_at(1) {
                Some(c) if is_name_start(c) => true,
                Some('-') => true,
                _ => self.is_valid_escape_at(1),
            },
            Some(c) if is_name_start(c) => true,
            Some('\\') => self.is_valid_escape_at(0),
            _ => false,
        }
    }

    fn would_start_number(&self) -> bool {
        match self.peek() {
            Some(c) if is_digit(c) => true,
            Some('+' | '-') => match self.peek_at(1) {
                Some(c) if is_digit(c) => true,
                Some('.') => matches!(self.peek_at(2), Some(c) if is_digit(c)),
                _ => false,
            },
            Some('.') => matches!(self.peek_at(1), Some(c) if is_digit(c)),
            _ => false,
        }
    }

    /// Consume an escape sequence; the leading `\` is at the cursor.
    /// Returns the decoded char, or `None` when the escape is invalid
    /// (backslash + newline — the ident ends and the backslash is dropped).
    fn consume_escape(&mut self) -> Option<char> {
        // caller has verified `\` is present
        self.next_char(); // consume '\'
        match self.peek() {
            None => Some(REPLACEMENT),
            Some(c) if is_newline(c) => None,
            Some(c) if is_hex(c) => {
                let mut value: u32 = 0;
                let mut count = 0;
                while count < 6 {
                    match self.peek() {
                        Some(h) if is_hex(h) => {
                            value = value * 16 + h.to_digit(16).unwrap_or(0);
                            self.next_char();
                            count += 1;
                        }
                        _ => break,
                    }
                }
                // Consume one whitespace terminator (CRLF counts as one).
                match self.peek() {
                    Some(c) if is_whitespace(c) => {
                        self.next_char();
                        if c == '\r' && self.peek() == Some('\n') {
                            self.next_char();
                        }
                    }
                    _ => {}
                }
                if value == 0 || value > 0x10FFFF || (0xD800..0xE000).contains(&value) {
                    Some(REPLACEMENT)
                } else {
                    Some(char::from_u32(value).unwrap_or(REPLACEMENT))
                }
            }
            Some(c) => {
                self.next_char();
                Some(c)
            }
        }
    }

    fn consume_name(&mut self) -> String {
        let mut out = String::new();
        loop {
            match self.peek() {
                Some(c) if is_name_char(c) => {
                    out.push(c);
                    self.next_char();
                }
                Some('\\') if self.is_valid_escape_at(0) => {
                    if let Some(ch) = self.consume_escape() {
                        out.push(ch);
                    }
                }
                _ => break,
            }
        }
        out
    }

    /// Consume a numeric token; returns (value, repr, is_percentage, dimension_unit).
    fn consume_number(&mut self) -> (f64, String, bool, Option<String>) {
        let mut repr = String::new();
        if matches!(self.peek(), Some('+' | '-')) {
            repr.push(self.next_char().unwrap());
        }
        while matches!(self.peek(), Some(c) if is_digit(c)) {
            repr.push(self.next_char().unwrap());
        }
        if self.peek() == Some('.') && matches!(self.peek_at(1), Some(c) if is_digit(c)) {
            repr.push(self.next_char().unwrap());
            while matches!(self.peek(), Some(c) if is_digit(c)) {
                repr.push(self.next_char().unwrap());
            }
        }
        // Exponent, only when followed by a digit.
        if matches!(self.peek(), Some('e' | 'E')) {
            let mut ok = matches!(self.peek_at(1), Some(c) if is_digit(c));
            if !ok && matches!(self.peek_at(1), Some('+' | '-')) {
                ok = matches!(self.peek_at(2), Some(c) if is_digit(c));
            }
            if ok {
                repr.push(self.next_char().unwrap());
                if matches!(self.peek(), Some('+' | '-')) {
                    repr.push(self.next_char().unwrap());
                }
                while matches!(self.peek(), Some(c) if is_digit(c)) {
                    repr.push(self.next_char().unwrap());
                }
            }
        }
        let value: f64 = repr.parse().unwrap_or(0.0);
        if self.peek() == Some('%') {
            self.next_char();
            return (value, repr, true, None);
        }
        if self.would_start_ident() {
            let unit = self.consume_name();
            return (value, repr, false, Some(unit));
        }
        (value, repr, false, None)
    }

    fn consume_string(&mut self, quote: char) -> Token {
        // opening quote already consumed
        let mut out = String::new();
        loop {
            match self.peek() {
                None => return Token::Str(out),
                Some(c) if is_newline(c) => return Token::BadString,
                Some(c) if c == quote => {
                    self.next_char();
                    return Token::Str(out);
                }
                Some('\\') => {
                    // Line continuation: backslash + newline consumes both.
                    if let Some(n) = self.peek_at(1) {
                        if is_newline(n) {
                            self.next_char(); // backslash
                            self.next_char(); // newline
                            if n == '\r' && self.peek() == Some('\n') {
                                self.next_char();
                            }
                            continue;
                        }
                    }
                    if self.peek_at(1).is_none() {
                        // backslash at EOF: string ends
                        self.next_char();
                        return Token::Str(out);
                    }
                    match self.consume_escape() {
                        Some(ch) => out.push(ch),
                        None => { /* backslash+newline handled above; unreachable */ }
                    }
                }
                Some(c) => {
                    out.push(c);
                    self.next_char();
                }
            }
        }
    }

    /// After `url(` has been consumed. Returns Url or BadUrl.
    fn consume_url(&mut self) -> Token {
        // Skip whitespace.
        while matches!(self.peek(), Some(c) if is_whitespace(c)) {
            self.next_char();
        }
        match self.peek() {
            Some('"') | Some('\'') => {
                let q = self.next_char().unwrap();
                match self.consume_string(q) {
                    Token::Str(s) => {
                        while matches!(self.peek(), Some(c) if is_whitespace(c)) {
                            self.next_char();
                        }
                        match self.peek() {
                            Some(')') => {
                                self.next_char();
                                Token::Url(s)
                            }
                            None => Token::Url(s),
                            _ => {
                                self.consume_bad_url();
                                Token::BadUrl
                            }
                        }
                    }
                    _ => {
                        self.consume_bad_url();
                        Token::BadUrl
                    }
                }
            }
            Some(')') => {
                self.next_char();
                Token::Url(String::new())
            }
            None => Token::Url(String::new()),
            _ => {
                // Unquoted URL.
                let mut out = String::new();
                loop {
                    match self.peek() {
                        None => return Token::Url(out),
                        Some(')') => {
                            self.next_char();
                            return Token::Url(out);
                        }
                        Some(c) if is_whitespace(c) => {
                            while matches!(self.peek(), Some(c) if is_whitespace(c)) {
                                self.next_char();
                            }
                            match self.peek() {
                                Some(')') => {
                                    self.next_char();
                                    return Token::Url(out);
                                }
                                None => return Token::Url(out),
                                _ => {
                                    self.consume_bad_url();
                                    return Token::BadUrl;
                                }
                            }
                        }
                        Some('"') | Some('\'') | Some('(') => {
                            self.consume_bad_url();
                            return Token::BadUrl;
                        }
                        Some(c) if (c as u32) < 0x20 && c != '\t' => {
                            self.consume_bad_url();
                            return Token::BadUrl;
                        }
                        Some('\\') => {
                            if self.is_valid_escape_at(0) {
                                if let Some(ch) = self.consume_escape() {
                                    out.push(ch);
                                }
                            } else {
                                self.consume_bad_url();
                                return Token::BadUrl;
                            }
                        }
                        Some(c) => {
                            out.push(c);
                            self.next_char();
                        }
                    }
                }
            }
        }
    }

    fn consume_bad_url(&mut self) {
        loop {
            match self.peek() {
                None => return,
                Some(')') => {
                    self.next_char();
                    return;
                }
                Some('\\') => {
                    if self.is_valid_escape_at(0) {
                        let _ = self.consume_escape();
                    } else {
                        self.next_char();
                    }
                }
                Some(_) => {
                    self.next_char();
                }
            }
        }
    }

    /// Consume an ident-like token starting at the cursor.
    fn consume_ident_like(&mut self) -> Token {
        let name = self.consume_name();
        if self.peek() == Some('(') {
            if name.eq_ignore_ascii_case("url") {
                self.next_char(); // '('
                return self.consume_url();
            }
            self.next_char(); // '('
            return Token::Function(name);
        }
        Token::Ident(name)
    }

    pub fn next_token(&mut self) -> Token {
        loop {
            let Some(c) = self.peek() else {
                return Token::Eof;
            };
            match c {
                c if is_whitespace(c) => {
                    while matches!(self.peek(), Some(c) if is_whitespace(c)) {
                        self.next_char();
                    }
                    return Token::Whitespace;
                }
                '/' if self.peek_at(1) == Some('*') => {
                    self.next_char();
                    self.next_char();
                    let mut text = String::new();
                    loop {
                        match self.peek() {
                            None => return Token::Comment(text),
                            Some('*') if self.peek_at(1) == Some('/') => {
                                self.next_char();
                                self.next_char();
                                return Token::Comment(text);
                            }
                            Some(ch) => {
                                text.push(ch);
                                self.next_char();
                            }
                        }
                    }
                }
                '"' | '\'' => {
                    let q = self.next_char().unwrap();
                    return self.consume_string(q);
                }
                '#' => {
                    // Hash: # + name char or valid escape.
                    let next = self.peek_at(1);
                    let is_name = match next {
                        Some(ch) if is_name_char(ch) => true,
                        Some('\\') => self.is_valid_escape_at(1),
                        _ => false,
                    };
                    if is_name {
                        self.next_char(); // '#'
                        let first = self.peek();
                        let is_id = match first {
                            Some(ch) if is_name_start(ch) => true,
                            Some('\\') => self.is_valid_escape_at(0),
                            _ => false,
                        };
                        let value = self.consume_name();
                        return Token::Hash { value, is_id };
                    }
                    self.next_char();
                    return Token::Delim('#');
                }
                '(' => {
                    self.next_char();
                    return Token::LParen;
                }
                ')' => {
                    self.next_char();
                    return Token::RParen;
                }
                ',' => {
                    self.next_char();
                    return Token::Comma;
                }
                ':' => {
                    self.next_char();
                    return Token::Colon;
                }
                ';' => {
                    self.next_char();
                    return Token::Semicolon;
                }
                '[' => {
                    self.next_char();
                    return Token::LBracket;
                }
                ']' => {
                    self.next_char();
                    return Token::RBracket;
                }
                '{' => {
                    self.next_char();
                    return Token::LBrace;
                }
                '}' => {
                    self.next_char();
                    return Token::RBrace;
                }
                '<' if self.starts_with("<!--") => {
                    for _ in 0..4 {
                        self.next_char();
                    }
                    return Token::Cdo;
                }
                '-' if self.starts_with("-->") => {
                    for _ in 0..3 {
                        self.next_char();
                    }
                    return Token::Cdc;
                }
                '@' => {
                    if self.would_start_ident_at(1) {
                        self.next_char();
                        let name = self.consume_name();
                        return Token::AtKeyword(name);
                    }
                    self.next_char();
                    return Token::Delim('@');
                }
                _ if self.would_start_ident() => {
                    return self.consume_ident_like();
                }
                _ if self.would_start_number() => {
                    let (value, repr, is_pct, unit) = self.consume_number();
                    if is_pct {
                        return Token::Percentage { value };
                    }
                    if let Some(unit) = unit {
                        return Token::Dimension { value, unit };
                    }
                    return Token::Number { value, repr };
                }
                _ => {
                    self.next_char();
                    return Token::Delim(c);
                }
            }
        }
    }

    fn would_start_ident_at(&self, offset: usize) -> bool {
        // would_start_ident evaluated at pos+offset: emulate by checking chars.
        let first = self.peek_at(offset);
        let second = self.peek_at(offset + 1);
        let third = self.peek_at(offset + 2);
        match first {
            Some('-') => match second {
                Some(c) if is_name_start(c) => true,
                Some('-') => true,
                Some('\\') => !matches!(third, Some(c) if is_newline(c)),
                _ => false,
            },
            Some(c) if is_name_start(c) => true,
            Some('\\') => !matches!(second, Some(c) if is_newline(c)),
            _ => false,
        }
    }
}

/// Tokenize the whole input; the returned vector ends with `Eof`.
/// Comments are included; the parser skips them.
pub fn tokenize(input: &str) -> Vec<Token> {
    let mut tok = Tokenizer::new(input);
    let mut out = Vec::new();
    loop {
        let t = tok.next_token();
        let done = matches!(t, Token::Eof);
        out.push(t);
        if done {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ident_function_atkeyword_hash() {
        let toks = tokenize("div url( foo ) @media #main #123");
        assert!(matches!(&toks[0], Token::Ident(s) if s == "div"));
        // "url(" with whitespace before quote? url( foo ) is unquoted url "foo"
        assert!(matches!(&toks[2], Token::Url(s) if s == "foo"));
        assert!(matches!(&toks[4], Token::AtKeyword(s) if s == "media"));
        assert!(matches!(&toks[6], Token::Hash{value, is_id:true} if value=="main"));
        assert!(matches!(&toks[8], Token::Hash{value, is_id:false} if value=="123"));
    }

    #[test]
    fn escapes() {
        // \41 -> 'A', \0 -> U+FFFD, surrogate -> U+FFFD. Note: the space
        // after \41 is consumed as the escape terminator, so a second
        // space is needed to separate the idents.
        assert!(matches!(&tokenize(r"\41")[0], Token::Ident(s) if s == "A"));
        assert!(matches!(&tokenize(r"\0")[0], Token::Ident(s) if s == "\u{FFFD}"));
        assert!(matches!(&tokenize(r"\D800")[0], Token::Ident(s) if s == "\u{FFFD}"));
        // \41 followed by two spaces: first is terminator, second separates.
        let toks = tokenize(r"\41  \0");
        assert!(matches!(&toks[0], Token::Ident(s) if s == "A"));
        assert!(matches!(&toks[2], Token::Ident(s) if s == "\u{FFFD}"));
    }

    #[test]
    fn strings_and_bad_strings() {
        let toks = tokenize("\"hello\" 'a\\'b' \"bad\n\"");
        assert!(matches!(&toks[0], Token::Str(s) if s == "hello"));
        assert!(matches!(&toks[2], Token::Str(s) if s == "a'b"));
        assert!(matches!(&toks[4], Token::BadString));
    }

    #[test]
    fn crlf_in_string_is_bad_string() {
        let toks = tokenize("\"bad\r\n\"");
        assert!(matches!(&toks[0], Token::BadString));
    }

    #[test]
    fn numbers_dimensions_percentages() {
        let toks = tokenize("10 1.5e2 -3.5px 50% +2 .5em 10e");
        assert!(matches!(&toks[0], Token::Number{value, ..} if *value == 10.0));
        assert!(matches!(&toks[2], Token::Number{value, ..} if *value == 150.0));
        assert!(matches!(&toks[4], Token::Dimension{value, unit} if *value == -3.5 && unit=="px"));
        assert!(matches!(&toks[6], Token::Percentage{value} if *value == 50.0));
        assert!(matches!(&toks[8], Token::Number{value, ..} if *value == 2.0));
        assert!(matches!(&toks[10], Token::Dimension{value, unit} if *value == 0.5 && unit=="em"));
        // "10e" is a dimension with unit "e" (no digit after e)
        assert!(matches!(&toks[12], Token::Dimension{unit, ..} if unit=="e"));
    }

    #[test]
    fn comments_cdo_cdc_and_delims() {
        let toks = tokenize("/* hi */ <!-- --> a:b;c,d");
        assert!(matches!(&toks[0], Token::Comment(s) if s == " hi "));
        assert!(matches!(&toks[2], Token::Cdo));
        assert!(matches!(&toks[4], Token::Cdc));
        assert!(matches!(&toks[7], Token::Colon));
        assert!(matches!(&toks[9], Token::Semicolon));
        assert!(matches!(&toks[11], Token::Comma));
    }

    #[test]
    fn unterminated_comment_and_string_do_not_panic() {
        let toks = tokenize("/* never ends \"unterminated");
        assert!(matches!(&toks[0], Token::Comment(_)));
        let toks2 = tokenize("\"unterminated");
        assert!(matches!(&toks2[0], Token::Str(_)));
    }

    #[test]
    fn bad_url() {
        let toks = tokenize("url(foo\"bar) url(a b) ");
        assert!(matches!(&toks[0], Token::BadUrl));
        assert!(matches!(&toks[2], Token::BadUrl));
    }

    #[test]
    fn url_quoted() {
        let toks = tokenize("url(\"a b.png\")");
        assert!(matches!(&toks[0], Token::Url(s) if s == "a b.png"));
    }
}
