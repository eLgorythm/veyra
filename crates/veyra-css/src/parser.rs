//! CSS parser: token-stream based, brace-depth aware, error-recovering.
use crate::error::CssError;
use crate::selector::SelectorList;
use crate::stylesheet::{
    CssRule, CssStyleDeclaration, Declaration, KeyframeRule, StyleRule, Stylesheet,
};
use crate::tokenizer::{tokenize, tokens_to_css, Token};
use crate::value::CssValue;

/// M203 A200-H19: maximum nesting depth of block at-rules
/// (`@media`/`@supports`/`@font-face`). Real stylesheets nest a
/// handful deep; beyond this the block is consumed iteratively
/// and dropped with an error instead of recursing until the
/// stack overflows (tens of thousands of nested `@media`).
pub const MAX_AT_RULE_DEPTH: usize = 64;

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    errors: Vec<CssError>,
    /// Current block at-rule nesting depth (H19 cap).
    depth: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or(&Token::Eof)
    }
    fn bump(&mut self) -> Token {
        let t = self.peek().clone();
        if self.pos < self.tokens.len() {
            self.pos += 1;
        }
        t
    }
    fn skip_trivia(&mut self) {
        while matches!(self.peek(), Token::Whitespace | Token::Comment(_)) {
            self.pos += 1;
        }
    }
    fn skip_trivia_and_semi(&mut self) {
        while matches!(self.peek(), Token::Whitespace | Token::Comment(_) | Token::Semicolon) {
            self.pos += 1;
        }
    }
    fn err(&mut self, msg: &str) {
        self.errors.push(CssError::new(msg, self.pos));
    }

    /// Skip a balanced `{ ... }` block; cursor is at `{` or just after
    /// a token that opened it. Returns the raw inner text.
    fn consume_block_raw(&mut self) -> String {
        // Assume current token is LBrace.
        let mut depth = 0usize;
        let mut raw_tokens: Vec<Token> = Vec::new();
        loop {
            match self.peek() {
                Token::Eof => break,
                Token::LBrace => {
                    depth += 1;
                    if depth > 1 {
                        raw_tokens.push(self.bump());
                    } else {
                        self.bump();
                    }
                }
                Token::RBrace => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        self.bump();
                        break;
                    }
                    raw_tokens.push(self.bump());
                }
                _ => raw_tokens.push(self.bump()),
            }
        }
        tokens_to_css(&raw_tokens)
    }

    /// Skip tokens until `;` or a top-level `}` (not consumed) or EOF.
    fn skip_to_semi_or_brace(&mut self) {
        let mut depth = 0usize;
        loop {
            match self.peek() {
                Token::Eof => break,
                Token::Semicolon if depth == 0 => {
                    self.bump();
                    break;
                }
                Token::RBrace if depth == 0 => break,
                Token::LBrace | Token::LParen | Token::LBracket => {
                    depth += 1;
                    self.bump();
                }
                Token::RBrace | Token::RParen | Token::RBracket => {
                    depth = depth.saturating_sub(1);
                    self.bump();
                }
                _ => {
                    self.bump();
                }
            }
        }
    }

    /// Parse rules until EOF or a closing `}` (consumed when `in_block`).
    fn parse_rule_list(&mut self, in_block: bool) -> Vec<CssRule> {
        let mut rules = Vec::new();
        loop {
            self.skip_trivia_and_semi();
            match self.peek() {
                Token::Eof => break,
                Token::RBrace => {
                    if in_block {
                        self.bump();
                        break;
                    }
                    // Stray `}` at top level: skip it and continue.
                    self.bump();
                }
                Token::AtKeyword(_) => {
                    if let Some(rule) = self.parse_at_rule() {
                        rules.push(rule);
                    }
                }
                _ => {
                    if let Some(rule) = self.parse_qualified_rule() {
                        rules.push(rule);
                    }
                }
            }
        }
        rules
    }

    fn parse_at_rule(&mut self) -> Option<CssRule> {
        let name = match self.bump() {
            Token::AtKeyword(n) => n.to_ascii_lowercase(),
            _ => return None,
        };
        // Collect prelude tokens until `{`, `;`, or EOF.
        let mut prelude: Vec<Token> = Vec::new();
        let mut terminator = 0u8; // 0=eof, 1=brace, 2=semi
        loop {
            match self.peek() {
                Token::Eof => break,
                Token::LBrace => {
                    terminator = 1;
                    break;
                }
                Token::Semicolon => {
                    terminator = 2;
                    break;
                }
                _ => prelude.push(self.bump()),
            }
        }
        let prelude_str = tokens_to_css(&prelude).trim().to_string();
        match name.as_str() {
            "media" | "supports" | "container" => {
                if terminator != 1 {
                    if terminator == 2 {
                        self.bump();
                    }
                    self.err(&format!("@{name} without a block"));
                    return None;
                }
                if self.depth >= MAX_AT_RULE_DEPTH {
                    // H19: consume the whole block iteratively
                    // and drop the rule; never recurse deeper.
                    self.consume_block_raw();
                    self.err(&format!("@{name} nested deeper than {MAX_AT_RULE_DEPTH}; block dropped"));
                    return None;
                }
                self.bump(); // '{'
                self.depth += 1;
                let inner = self.parse_rule_list(true);
                self.depth -= 1;
                if name == "media" {
                    Some(CssRule::Media { condition: prelude_str, rules: inner })
                } else if name == "supports" {
                    Some(CssRule::Supports { condition: prelude_str, rules: inner })
                } else {
                    // M223: `@container [name] <condition>` — an
                    // optional leading ident (not `not`/`and`/`or`/
                    // `style`) is the container name.
                    let (cname, condition) = split_container_prelude(&prelude_str);
                    Some(CssRule::Container { name: cname, condition, rules: inner })
                }
            }
            "import" => {
                if terminator == 2 {
                    self.bump();
                } else if terminator == 1 {
                    // @import with a block: consume it and drop the rule.
                    self.consume_block_raw();
                    self.err("@import with a block is invalid");
                    return None;
                }
                let (url, media, supports, layer) = parse_import_prelude(&prelude);
                Some(CssRule::Import { url, media, supports, layer })
            }
            "layer" => {
                // M219: `@layer name { ... }`, `@layer { ... }`
                // (anonymous), `@layer a, b.c;` (order statement).
                let names: Vec<String> = prelude_str
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                if terminator == 1 {
                    if names.len() > 1 {
                        self.consume_block_raw();
                        self.err("@layer block with multiple names is invalid");
                        return None;
                    }
                    if self.depth >= MAX_AT_RULE_DEPTH {
                        self.consume_block_raw();
                        self.err("@layer nested too deep; block dropped");
                        return None;
                    }
                    self.bump(); // '{'
                    self.depth += 1;
                    let inner = self.parse_rule_list(true);
                    self.depth -= 1;
                    Some(CssRule::Layer {
                        name: names.into_iter().next(),
                        rules: inner,
                    })
                } else {
                    if terminator == 2 {
                        self.bump();
                    }
                    if names.is_empty() {
                        self.err("@layer statement without names");
                        return None;
                    }
                    Some(CssRule::LayerStatement { names })
                }
            }
            "font-face" => {
                if terminator != 1 {
                    if terminator == 2 {
                        self.bump();
                    }
                    self.err("@font-face without a block");
                    return None;
                }
                if self.depth >= MAX_AT_RULE_DEPTH {
                    self.consume_block_raw();
                    self.err("@font-face nested too deep; block dropped");
                    return None;
                }
                self.bump();
                self.depth += 1;
                let decls = self.parse_declarations();
                self.depth -= 1;
                Some(CssRule::FontFace { declarations: decls })
            }
            "keyframes" | "-webkit-keyframes" => {
                // M265: `@keyframes <custom-ident|string> { ... }`.
                // A missing/reserved name invalidates the rule.
                let kf_name = parse_keyframes_name(&prelude_str);
                if terminator != 1 {
                    if terminator == 2 {
                        self.bump();
                    }
                    self.err("@keyframes without a block");
                    return None;
                }
                if self.depth >= MAX_AT_RULE_DEPTH {
                    self.consume_block_raw();
                    self.err("@keyframes nested too deep; block dropped");
                    return None;
                }
                let Some(kf_name) = kf_name else {
                    self.consume_block_raw();
                    self.err("@keyframes with an invalid name; rule dropped");
                    return None;
                };
                self.bump(); // '{'
                self.depth += 1;
                let frames = self.parse_keyframe_blocks();
                self.depth -= 1;
                Some(CssRule::Keyframes { name: kf_name, frames })
            }
            _ => {
                // Unknown at-rule: keep for serialization, consume safely.
                if terminator == 1 {
                    let block = self.consume_block_raw();
                    Some(CssRule::Unknown { name, prelude: prelude_str, block: Some(block) })
                } else {
                    if terminator == 2 {
                        self.bump();
                    }
                    Some(CssRule::Unknown { name, prelude: prelude_str, block: None })
                }
            }
        }
    }

    fn parse_qualified_rule(&mut self) -> Option<CssRule> {
        // Prelude until `{`, `;`, `}`, EOF.
        let mut prelude: Vec<Token> = Vec::new();
        loop {
            match self.peek() {
                Token::Eof | Token::Semicolon | Token::RBrace => {
                    // No block: drop.
                    if matches!(self.peek(), Token::Semicolon) {
                        self.bump();
                    }
                    return None;
                }
                Token::LBrace => break,
                Token::AtKeyword(_) => {
                    // At-rule starting inside a prelude — shouldn't happen
                    // at rule-list level; drop.
                    return None;
                }
                _ => prelude.push(self.bump()),
            }
        }
        let prelude_str = tokens_to_css(&prelude).trim().to_string();
        if prelude_str.is_empty() {
            self.bump(); // '{'
            let _ = self.consume_block_raw();
            self.err("empty rule prelude");
            return None;
        }
        let selectors = match SelectorList::parse(&prelude_str) {
            Ok(s) => s,
            Err(e) => {
                self.errors.push(e);
                self.bump(); // '{'
                let _ = self.consume_block_raw();
                return None;
            }
        };
        self.bump(); // '{'
        let declarations = self.parse_declarations();
        Some(CssRule::Style(StyleRule { selectors, declarations }))
    }

    /// M265: keyframe blocks until the closing `}` of the
    /// `@keyframes` block (consumed). Each block is a
    /// selector list (`from`/`to`/`<percentage>`, comma
    /// separated) and a declaration block. A block with an
    /// invalid selector is dropped alone (the rest of the
    /// rule survives); `!important` declarations inside a
    /// keyframe are ignored (flag stripped).
    fn parse_keyframe_blocks(&mut self) -> Vec<KeyframeRule> {
        let mut frames = Vec::new();
        loop {
            self.skip_trivia_and_semi();
            match self.peek() {
                Token::Eof => break,
                Token::RBrace => {
                    self.bump();
                    break;
                }
                _ => {}
            }
            // Selector prelude until `{`.
            let mut prelude: Vec<Token> = Vec::new();
            let mut has_block = false;
            loop {
                match self.peek() {
                    Token::Eof => break,
                    Token::LBrace => {
                        has_block = true;
                        break;
                    }
                    Token::RBrace => break,
                    _ => prelude.push(self.bump()),
                }
            }
            if !has_block {
                break;
            }
            let key_text = tokens_to_css(&prelude).trim().to_string();
            self.bump(); // '{'
            let mut declarations = self.parse_declarations();
            let Some(offsets) = parse_keyframe_selectors(&key_text) else {
                self.err("invalid keyframe selector; block dropped");
                continue;
            };
            for decl in &mut declarations.declarations {
                decl.important = false;
            }
            frames.push(KeyframeRule { offsets, key_text, declarations });
        }
        frames
    }

    /// Parse declarations until `}` (consumed) or EOF.
    fn parse_declarations(&mut self) -> CssStyleDeclaration {
        let mut decls = CssStyleDeclaration::default();
        loop {
            self.skip_trivia_and_semi();
            match self.peek() {
                Token::Eof => break,
                Token::RBrace => {
                    self.bump();
                    break;
                }
                Token::AtKeyword(_) => {
                    // Nested at-rule inside a declaration block: skip it.
                    let _ = self.parse_at_rule();
                }
                Token::Ident(_) => {
                    if let Some(d) = self.parse_declaration() {
                        decls.declarations.push(d);
                    }
                }
                _ => {
                    // Bad token: skip to next ';' or '}'.
                    self.err("unexpected token in declaration block");
                    self.skip_to_semi_or_brace();
                }
            }
        }
        decls
    }

    fn parse_declaration(&mut self) -> Option<Declaration> {
        let property = match self.bump() {
            Token::Ident(name) => name,
            _ => return None,
        };
        let is_custom = property.starts_with("--");
        let prop_name = if is_custom {
            property.clone()
        } else {
            property.to_ascii_lowercase()
        };
        self.skip_trivia();
        if !matches!(self.peek(), Token::Colon) {
            self.err(&format!("declaration `{prop_name}` missing `:`"));
            self.skip_to_semi_or_brace();
            return None;
        }
        self.bump(); // ':'
        // Collect value tokens until ';' or '}' at depth 0.
        let mut value_tokens: Vec<Token> = Vec::new();
        let mut depth_paren = 0usize;
        let mut depth_bracket = 0usize;
        let mut nested_block = false;
        loop {
            match self.peek() {
                Token::Eof => break,
                Token::Semicolon if depth_paren == 0 && depth_bracket == 0 => {
                    self.bump();
                    break;
                }
                Token::RBrace if depth_paren == 0 && depth_bracket == 0 => break,
                Token::LBrace => {
                    nested_block = true;
                    // Consume the nested block, then drop the declaration.
                    self.bump();
                    let _ = self.consume_block_raw();
                    break;
                }
                Token::LParen => {
                    depth_paren += 1;
                    value_tokens.push(self.bump());
                }
                Token::RParen => {
                    depth_paren = depth_paren.saturating_sub(1);
                    value_tokens.push(self.bump());
                }
                Token::LBracket => {
                    depth_bracket += 1;
                    value_tokens.push(self.bump());
                }
                Token::RBracket => {
                    depth_bracket = depth_bracket.saturating_sub(1);
                    value_tokens.push(self.bump());
                }
                _ => value_tokens.push(self.bump()),
            }
        }
        if nested_block {
            self.err(&format!("nested block in declaration `{prop_name}`"));
            // Skip to end of declaration.
            self.skip_to_semi_or_brace();
            return None;
        }
        // Trim trivia.
        while matches!(value_tokens.first(), Some(Token::Whitespace) | Some(Token::Comment(_))) {
            value_tokens.remove(0);
        }
        while matches!(value_tokens.last(), Some(Token::Whitespace) | Some(Token::Comment(_))) {
            value_tokens.pop();
        }
        if value_tokens.is_empty() {
            self.err(&format!("declaration `{prop_name}` has an empty value"));
            return None;
        }
        // !important: trailing `!` + ident `important` (ws allowed between).
        let mut important = false;
        let mut trimmed = value_tokens.clone();
        // Strip trailing whitespace.
        while matches!(trimmed.last(), Some(Token::Whitespace) | Some(Token::Comment(_))) {
            trimmed.pop();
        }
        if let Some(Token::Ident(last)) = trimmed.last() {
            if last.eq_ignore_ascii_case("important") {
                // Walk back over trivia to find `!`.
                let mut idx = trimmed.len() - 1;
                while idx > 0 && matches!(trimmed[idx - 1], Token::Whitespace | Token::Comment(_)) {
                    idx -= 1;
                }
                if idx > 0 {
                    if let Token::Delim('!') = trimmed[idx - 1] {
                        important = true;
                        trimmed.truncate(idx - 1);
                        while matches!(trimmed.last(), Some(Token::Whitespace) | Some(Token::Comment(_))) {
                            trimmed.pop();
                        }
                    }
                }
            }
        }
        if trimmed.is_empty() {
            self.err(&format!("declaration `{prop_name}` has an empty value"));
            return None;
        }
        let raw_value = tokens_to_css(&trimmed).trim().to_string();
        let value = if is_custom {
            // Custom properties keep their raw component list verbatim.
            let vals = CssValue::parse_list(&raw_value);
            if vals.len() == 1 {
                vals.into_iter().next().unwrap()
            } else {
                CssValue::List(vals)
            }
        } else if raw_value.contains(',') || trimmed.iter().any(|t| matches!(t, Token::Whitespace)) {
            let vals = CssValue::parse_list(&raw_value);
            if vals.len() == 1 {
                vals.into_iter().next().unwrap()
            } else {
                CssValue::List(vals)
            }
        } else {
            CssValue::parse(&raw_value)
        };
        Some(Declaration { property: prop_name, value, important, raw_value })
    }
}

fn parse_import_prelude(
    prelude: &[Token],
) -> (String, String, Option<String>, Option<Option<String>>) {
    let mut url = String::new();
    let mut i = 0;
    while i < prelude.len() {
        match &prelude[i] {
            Token::Whitespace | Token::Comment(_) => {
                i += 1;
            }
            Token::Url(u) => {
                url = u.clone();
                i += 1;
                break;
            }
            Token::Str(s) => {
                url = s.clone();
                i += 1;
                break;
            }
            _ => break,
        }
    }
    // M219: after the URL, `@import` allows `layer` /
    // `layer(<name>)` and `supports(<condition>)` before the
    // media query list (CSS Cascade 5 §3.1). Accept either
    // order; everything else is media text.
    let mut supports: Option<String> = None;
    let mut layer: Option<Option<String>> = None;
    let mut rest: Vec<Token> = Vec::new();
    while i < prelude.len() {
        match &prelude[i] {
            Token::Whitespace | Token::Comment(_) if rest.is_empty() => {
                i += 1;
            }
            Token::Ident(name) if rest.is_empty() && name.eq_ignore_ascii_case("layer") => {
                layer = Some(None);
                i += 1;
            }
            Token::Function(name)
                if rest.is_empty()
                    && (name.eq_ignore_ascii_case("layer")
                        || name.eq_ignore_ascii_case("supports")) =>
            {
                let is_layer = name.eq_ignore_ascii_case("layer");
                // Collect the balanced (...) argument; the
                // Function token already consumed the '('.
                let mut depth = 1usize;
                let mut inner: Vec<Token> = Vec::new();
                i += 1;
                while i < prelude.len() && depth > 0 {
                    match &prelude[i] {
                        Token::Function(_) | Token::LParen => {
                            depth += 1;
                            inner.push(prelude[i].clone());
                        }
                        Token::RParen => {
                            depth -= 1;
                            if depth > 0 {
                                inner.push(prelude[i].clone());
                            }
                        }
                        tok => inner.push(tok.clone()),
                    }
                    i += 1;
                }
                let text = tokens_to_css(&inner).trim().to_string();
                if is_layer {
                    layer = Some(if text.is_empty() { None } else { Some(text) });
                } else {
                    supports = Some(text);
                }
            }
            tok => {
                rest.push(tok.clone());
                i += 1;
            }
        }
    }
    let media = tokens_to_css(&rest).trim().to_string();
    (url, media, supports, layer)
}

pub fn parse_stylesheet(input: &str) -> Stylesheet {
    let tokens = tokenize(input);
    let mut parser = Parser { tokens, pos: 0, errors: Vec::new(), depth: 0 };
    let rules = parser.parse_rule_list(false);
    Stylesheet { rules, errors: parser.errors }
}

/// M239: parse exactly one rule (CSSOM insertRule's parse a
/// CSS rule). `None` for empty input, an invalid rule, or
/// trailing non-trivia after the first rule — the caller maps
/// that to `SyntaxError`. Declaration-level errors inside a
/// valid rule do not fail the parse (invalid declarations are
/// dropped, per CSS error recovery).
pub fn parse_single_rule(input: &str) -> Option<CssRule> {
    let tokens = tokenize(input);
    let mut parser = Parser { tokens, pos: 0, errors: Vec::new(), depth: 0 };
    parser.skip_trivia();
    let rule = match parser.peek() {
        Token::Eof => return None,
        Token::AtKeyword(_) => parser.parse_at_rule()?,
        _ => parser.parse_qualified_rule()?,
    };
    parser.skip_trivia();
    if !matches!(parser.peek(), Token::Eof) {
        return None;
    }
    Some(rule)
}

pub fn parse_declaration_list(input: &str) -> CssStyleDeclaration {
    // Wrap in a synthetic block so parse_declarations can run: reuse the
    // token parser directly on the input tokens.
    let tokens = tokenize(input);
    let mut parser = Parser { tokens, pos: 0, errors: Vec::new(), depth: 0 };
    // parse_declarations expects to stop at `}` or EOF; inline input has
    // no braces, so it runs to EOF.
    parser.parse_declarations()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qualified_rules_and_important() {
        let sheet = Stylesheet::parse("p { color: red; margin: 0 !important; } div { display: block }");
        assert_eq!(sheet.rules.len(), 2);
        assert!(sheet.errors.is_empty());
        let rules = sheet.style_rules();
        assert_eq!(rules.len(), 2);
        let first = &rules[0].declarations;
        assert_eq!(first.get("color").unwrap().value, CssValue::Color(crate::value::Color::rgb(255, 0, 0)));
        assert!(first.get("margin").unwrap().important);
    }

    #[test]
    fn at_rules() {
        let sheet = Stylesheet::parse("@import url(\"a.css\") screen; @media screen { p { color: blue } } @font-face { font-family: X; src: url(x.woff); } @supports (display: grid) { div { display: grid } } @unknown foo { bar: baz; }");
        assert_eq!(sheet.rules.len(), 5);
        assert!(matches!(&sheet.rules[0], CssRule::Import { url, .. } if url == "a.css"));
        assert!(matches!(&sheet.rules[1], CssRule::Media { condition, .. } if condition == "screen"));
        assert!(matches!(&sheet.rules[2], CssRule::FontFace { .. }));
        assert!(matches!(&sheet.rules[3], CssRule::Supports { .. }));
        assert!(matches!(&sheet.rules[4], CssRule::Unknown { .. }));
        assert_eq!(sheet.style_rules().len(), 2);
    }

    #[test]
    fn m265_keyframes_parser() {
        let sheet = Stylesheet::parse(
            "@keyframes fade { from { opacity: 0 } 50% { opacity: .5 !important } to { opacity: 1 } }",
        );
        match &sheet.rules[0] {
            CssRule::Keyframes { name, frames } => {
                assert_eq!(name, "fade");
                assert_eq!(frames.len(), 3);
                assert_eq!(frames[0].offsets, vec![0.0]);
                assert_eq!(frames[1].offsets, vec![0.5]);
                assert_eq!(frames[2].offsets, vec![1.0]);
                // !important inside keyframes is stripped.
                assert!(!frames[1].declarations.declarations[0].important);
            }
            other => panic!("expected keyframes, got {other:?}"),
        }
        // Invalid keyframe selector drops that block only;
        // out-of-range percentages are invalid.
        let sheet = Stylesheet::parse(
            "@keyframes x { 150% { opacity: 0 } banana { opacity: .5 } to { opacity: 1 } }",
        );
        match &sheet.rules[0] {
            CssRule::Keyframes { frames, .. } => assert_eq!(frames.len(), 1),
            other => panic!("expected keyframes, got {other:?}"),
        }
        // Reserved/invalid name drops the rule.
        let sheet = Stylesheet::parse("@keyframes none { to { opacity: 1 } } p { color: red }");
        assert_eq!(sheet.rules.len(), 1);
    }

    #[test]
    fn m219_layer_and_import_conditions() {
        let sheet = Stylesheet::parse(
            "@layer base, theme; @import url(\"a.css\") layer(theme) supports((display: grid)) screen; @import \"b.css\" layer; @layer base { p { color: red } } @layer { p { color: blue } }",
        );
        assert!(matches!(&sheet.rules[0], CssRule::LayerStatement { names } if names == &vec!["base".to_string(), "theme".to_string()]));
        match &sheet.rules[1] {
            CssRule::Import { url, media, supports, layer } => {
                assert_eq!(url, "a.css");
                assert_eq!(media, "screen");
                assert_eq!(supports.as_deref(), Some("(display: grid)"));
                assert_eq!(layer, &Some(Some("theme".to_string())));
            }
            other => panic!("expected import, got {other:?}"),
        }
        assert!(matches!(&sheet.rules[2], CssRule::Import { layer: Some(None), .. }));
        assert!(matches!(&sheet.rules[3], CssRule::Layer { name: Some(n), .. } if n == "base"));
        assert!(matches!(&sheet.rules[4], CssRule::Layer { name: None, .. }));
        assert_eq!(sheet.style_rules().len(), 2);
    }

    #[test]
    fn error_recovery() {
        let sheet = Stylesheet::parse("p { color: ; } bad selector !!! { color: red } div { color: green } p { color: blue ");
        // bad selector rule dropped, valid rules kept
        assert!(sheet.style_rules().iter().any(|r| r.declarations.get("color").is_some()));
        assert!(!sheet.errors.is_empty());
        let colors: Vec<String> = sheet
            .style_rules()
            .iter()
            .filter_map(|r| r.declarations.get("color").map(|d| d.raw_value.clone()))
            .collect();
        assert!(colors.contains(&"green".to_string()));
        assert!(colors.contains(&"blue".to_string()));
    }

    #[test]
    fn stray_brace_and_unclosed() {
        let sheet = Stylesheet::parse("} p { color: red }");
        assert_eq!(sheet.style_rules().len(), 1);
        let sheet2 = Stylesheet::parse("p { color: red; ");
        assert_eq!(sheet2.style_rules().len(), 1);
    }

    #[test]
    fn inline_style() {
        let decls = crate::parse_inline_style("color: red; font-size: 12px !important; bad; width");
        assert_eq!(decls.get("color").unwrap().raw_value, "red");
        assert!(decls.get("font-size").unwrap().important);
        assert!(decls.get("bad").is_none());
    }

    #[test]
    fn serialization_round_trip() {
        let css = "p { color: red; margin: 0; }\n@media screen { div { display: block; } }";
        let sheet = Stylesheet::parse(css);
        let out = sheet.to_css();
        let sheet2 = Stylesheet::parse(&out);
        assert_eq!(sheet2.style_rules().len(), 2);
        assert_eq!(sheet2.rules.len(), sheet.rules.len());
    }

    // M203 A200-H19: tens of thousands of nested @media must
    // degrade to a dropped block + error, not a stack overflow.
    #[test]
    fn deeply_nested_at_rules_are_capped_not_crashing() {
        let mut css = "@media screen {".repeat(50_000);
        css.push_str("p { color: red }");
        css.push_str(&"}".repeat(50_000));
        css.push_str("div { color: green }");
        let sheet = Stylesheet::parse(&css);
        assert!(!sheet.errors.is_empty(), "cap must be reported");
        // The rule after the capped block still parses.
        assert!(sheet
            .style_rules()
            .iter()
            .any(|r| r.declarations.get("color").is_some_and(|d| d.raw_value == "green")));
        // Nesting depth of the retained tree is bounded.
        fn depth(rules: &[CssRule]) -> usize {
            rules
                .iter()
                .map(|r| match r {
                    CssRule::Media { rules, .. } | CssRule::Supports { rules, .. } => {
                        1 + depth(rules)
                    }
                    _ => 0,
                })
                .max()
                .unwrap_or(0)
        }
        assert!(depth(&sheet.rules) <= MAX_AT_RULE_DEPTH);
        // Serialization of the capped tree is safe too.
        assert!(!sheet.to_css().is_empty());
        // Ordinary nesting is untouched.
        let ok = Stylesheet::parse("@media screen { @supports (display: grid) { p { color: blue } } }");
        assert!(ok.errors.is_empty());
        assert_eq!(ok.style_rules().len(), 1);
    }

    #[test]
    fn custom_properties_kept() {
        let sheet = Stylesheet::parse(":root { --main: #ff0000; color: var(--main); }");
        let decls = &sheet.style_rules()[0].declarations;
        assert_eq!(decls.get("--main").unwrap().property, "--main");
        assert!(matches!(decls.get("color").unwrap().value, CssValue::Var(_)));
    }
}

/// M265: `@keyframes` name — a custom ident or a string.
/// Reserved keywords (`none`, `initial`, … and the
/// animation shorthand keywords) are invalid names.
fn parse_keyframes_name(prelude: &str) -> Option<String> {
    let t = prelude.trim();
    if t.is_empty() {
        return None;
    }
    if (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
        || (t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2)
    {
        let inner = &t[1..t.len() - 1];
        return if inner.is_empty() { None } else { Some(inner.to_string()) };
    }
    if t.split_whitespace().count() != 1 {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "none" | "initial" | "inherit" | "unset" | "revert" | "default"
    ) {
        return None;
    }
    Some(t.to_string())
}

/// M265: keyframe selector list → offsets in [0, 1].
/// `from` = 0, `to` = 1, `N%` = N/100 (N outside 0..=100
/// invalidates the block, per spec).
fn parse_keyframe_selectors(text: &str) -> Option<Vec<f64>> {
    let mut offsets = Vec::new();
    for part in text.split(',') {
        let p = part.trim().to_ascii_lowercase();
        let offset = match p.as_str() {
            "from" => 0.0,
            "to" => 1.0,
            _ => {
                let num = p.strip_suffix('%')?.trim().parse::<f64>().ok()?;
                if !(0.0..=100.0).contains(&num) {
                    return None;
                }
                num / 100.0
            }
        };
        offsets.push(offset);
    }
    if offsets.is_empty() {
        None
    } else {
        Some(offsets)
    }
}

/// M223: split an `@container` prelude into the optional
/// container name and the query condition.
fn split_container_prelude(prelude: &str) -> (Option<String>, String) {
    let t = prelude.trim();
    if t.starts_with('(') || t.to_ascii_lowercase().starts_with("style(") {
        return (None, t.to_string());
    }
    let mut parts = t.splitn(2, char::is_whitespace);
    let first = parts.next().unwrap_or("");
    let rest = parts.next().unwrap_or("").trim();
    let lower = first.to_ascii_lowercase();
    if !first.is_empty()
        && !matches!(lower.as_str(), "not" | "and" | "or" | "style")
        && !rest.is_empty()
    {
        (Some(first.to_string()), rest.to_string())
    } else {
        (None, t.to_string())
    }
}
