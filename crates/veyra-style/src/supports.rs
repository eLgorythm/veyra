//! `@supports` condition evaluation (CSS Conditional 3 §3) — M147.
//!
//! ONE evaluator, shared by the `@supports` rule compiler
//! (`compiled.rs`) and `CSS.supports(conditionText)`
//! (`veyra-js/src/css_bindings.rs` — M87 Tier 2, closed here).
//! Pure function over strings, unit-tested without a Boa
//! runtime.
//!
//! Grammar:
//! - declaration conditions `(prop: value)` — validity reuses
//!   the existing predicate (`PropertyId::from_name` +
//!   `validate_value`; unknown property or invalid value →
//!   false, custom properties validate any value),
//! - `and` / `or` / `not`, nested parens,
//! - `selector(...)` — true iff the selector parses with
//!   Veyra's selector parser (`SelectorList::parse`).
//! Mixing `and` and `or` at the same level without parens is
//! invalid → false (spec). Unknown functions, unbalanced
//! input, bare declarations without parens → false.
//! Keywords (`and` / `or` / `not` / `selector`) are ASCII
//! case-insensitive, like the rest of CSS.
//!
//! Deliberate limit: a declaration value containing an
//! unmatched quote is invalid (the value scanner is
//! quote-aware, so a `)` inside a quoted string does not end
//! the value — but a quote that never closes makes the whole
//! condition false).

use veyra_css::{CssValue, SelectorList};

use crate::properties::{validate_value, PropertyId};

/// Evaluate a `@supports` / `CSS.supports()` condition string.
pub fn supports_condition(condition: &str) -> bool {
    let mut p = Parser {
        chars: condition.chars().collect(),
        pos: 0,
    };
    p.skip_ws();
    let Some(ok) = p.parse_condition() else {
        return false;
    };
    p.skip_ws();
    ok && p.pos == p.chars.len()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    And,
    Or,
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn at_end(&self) -> bool {
        self.pos >= self.chars.len()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(c) if c.is_whitespace()) {
            self.pos += 1;
        }
    }

    /// `<supports-condition>`: a chain of terms joined by ONE
    /// operator kind (`and`-only or `or`-only at this level).
    fn parse_condition(&mut self) -> Option<bool> {
        let mut result = self.parse_term()?;
        let mut op: Option<Op> = None;
        loop {
            self.skip_ws();
            if self.at_end() || self.peek() == Some(')') {
                break;
            }
            let word = self.parse_word()?;
            let cur = match word.as_str() {
                "and" => Op::And,
                "or" => Op::Or,
                _ => return None,
            };
            if let Some(prev) = op {
                if prev != cur {
                    // Mixing `and` and `or` without parens.
                    return None;
                }
            }
            op = Some(cur);
            let rhs = self.parse_term()?;
            result = match cur {
                Op::And => result && rhs,
                Op::Or => result || rhs,
            };
        }
        Some(result)
    }

    /// One term: an optional leading `not` over a single
    /// `<supports-in-parens>`.
    fn parse_term(&mut self) -> Option<bool> {
        self.skip_ws();
        if self.peek_word("not") {
            self.consume_word();
            self.skip_ws();
            let inner = self.parse_in_parens()?;
            return Some(!inner);
        }
        self.parse_in_parens()
    }

    /// `<supports-in-parens>`: `( <declaration> )`,
    /// `( <supports-condition> )`, or `selector(...)`.
    fn parse_in_parens(&mut self) -> Option<bool> {
        self.skip_ws();
        if self.peek_word_fn("selector") {
            // `selector( <complex-selector> )` — no outer parens.
            self.consume_word();
            // `peek_word_fn` already verified the `(` follows.
            self.pos += 1; // consume '('
            let inner = self.scan_balanced()?;
            // `scan_balanced` stops AT the closing ')'; consume it.
            debug_assert_eq!(self.peek(), Some(')'));
            self.pos += 1;
            return Some(SelectorList::parse(inner.trim()).is_ok());
        }
        if self.peek() != Some('(') {
            return None;
        }
        self.pos += 1; // consume '('
        self.skip_ws();
        let value = if self.peek() == Some('(')
            || self.peek_word("not")
            || self.peek_word_fn("selector")
        {
            // Nested condition: `( <supports-condition> )`.
            let inner = self.parse_condition()?;
            self.skip_ws();
            if self.peek() != Some(')') {
                return None;
            }
            self.pos += 1;
            inner
        } else {
            // Declaration: `prop : value`.
            let prop = self.parse_ident()?;
            if prop.is_empty() {
                return None;
            }
            self.skip_ws();
            if self.peek() != Some(':') {
                return None;
            }
            self.pos += 1; // consume ':'
            let value = self.scan_value()?;
            if value.trim().is_empty() {
                return None;
            }
            // `scan_value` stops at the closing ')' (depth 0);
            // consume it.
            if self.peek() != Some(')') {
                return None;
            }
            self.pos += 1;
            let id = PropertyId::from_name(&prop);
            validate_value(&id, &CssValue::parse(value.trim()))
        };
        Some(value)
    }

    /// Read an ident (`[A-Za-z0-9_-]+`, incl. `--x`).
    fn parse_ident(&mut self) -> Option<String> {
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                out.push(c);
                self.pos += 1;
            } else {
                break;
            }
        }
        Some(out)
    }

    /// Read one word (`[A-Za-z0-9_-]+`), lowercased. `None`
    /// when the next char cannot start a word.
    fn parse_word(&mut self) -> Option<String> {
        let word = self.parse_ident()?;
        if word.is_empty() {
            return None;
        }
        Some(word.to_ascii_lowercase())
    }

    /// True iff the next word (case-insensitive) is `word` and
    /// is followed by a non-ident char (word boundary).
    fn peek_word(&self, word: &str) -> bool {
        let mut i = self.pos;
        for wc in word.chars() {
            match self.chars.get(i) {
                Some(c) if c.eq_ignore_ascii_case(&wc) => i += 1,
                _ => return false,
            }
        }
        // Boundary: the char after must not continue the word.
        !matches!(self.chars.get(i), Some(c) if c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
    }

    /// True iff the next word is `word` and the char right after
    /// it is `(` (a function token: `selector(`).
    fn peek_word_fn(&self, word: &str) -> bool {
        let mut i = self.pos;
        for wc in word.chars() {
            match self.chars.get(i) {
                Some(c) if c.eq_ignore_ascii_case(&wc) => i += 1,
                _ => return false,
            }
        }
        self.chars.get(i) == Some(&'(')
    }

    fn consume_word(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    /// Scan a declaration value: everything up to the `)` that
    /// closes the current paren level (depth 0). Parens nest
    /// (`calc(...)`); a `)` inside a quoted string does not
    /// count. `None` on unbalanced input (end of input, or a
    /// quote that never closes). The closing `)` is NOT
    /// consumed.
    fn scan_value(&mut self) -> Option<String> {
        let start = self.pos;
        let mut depth = 0i32;
        let mut quote: Option<char> = None;
        while let Some(c) = self.peek() {
            if let Some(q) = quote {
                if c == q {
                    quote = None;
                }
                self.pos += 1;
                continue;
            }
            match c {
                '\'' | '"' => {
                    quote = Some(c);
                    self.pos += 1;
                }
                '(' => {
                    depth += 1;
                    self.pos += 1;
                }
                ')' => {
                    if depth == 0 {
                        return Some(self.chars[start..self.pos].iter().collect());
                    }
                    depth -= 1;
                    self.pos += 1;
                }
                _ => self.pos += 1,
            }
        }
        // End of input with no closing paren, or an open quote.
        None
    }

    /// Scan the inside of a `selector(...)` function: from the
    /// current position (just past `(`) to its matching `)`.
    /// Parens nest; quotes are honoured. `None` on unbalanced
    /// input. The closing `)` is NOT consumed.
    fn scan_balanced(&mut self) -> Option<String> {
        let start = self.pos;
        let mut depth = 1i32;
        let mut quote: Option<char> = None;
        while let Some(c) = self.peek() {
            if let Some(q) = quote {
                if c == q {
                    quote = None;
                }
                self.pos += 1;
                continue;
            }
            match c {
                '\'' | '"' => {
                    quote = Some(c);
                    self.pos += 1;
                }
                '(' => {
                    depth += 1;
                    self.pos += 1;
                }
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(self.chars[start..self.pos].iter().collect());
                    }
                    self.pos += 1;
                }
                _ => self.pos += 1,
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_declaration() {
        assert!(supports_condition("(display: grid)"));
        assert!(supports_condition("(width: 10px)"));
        assert!(supports_condition("  (width: 10px)  "));
        assert!(supports_condition("(width: calc(1px + 1px))"));
        assert!(!supports_condition("(foo: bar)"));
        assert!(!supports_condition("(width: banana)"));
        assert!(!supports_condition("(nosuchprop: 1px)"));
        assert!(!supports_condition("(width:)"));
        assert!(!supports_condition("(width)"));
        assert!(!supports_condition("()"));
        assert!(!supports_condition(""));
        assert!(!supports_condition("width: 10px"));
    }

    #[test]
    fn combinators() {
        assert!(supports_condition("(display: grid) and (color: red)"));
        assert!(!supports_condition("(display: grid) and (foo: bar)"));
        assert!(supports_condition("(display: grid) or (foo: bar)"));
        assert!(!supports_condition("(foo: bar) or (baz: qux)"));
        assert!(supports_condition("not (foo: bar)"));
        assert!(!supports_condition("not (display: grid)"));
        assert!(supports_condition("(display: grid) and not (foo: bar)"));
        assert!(supports_condition("not (foo: bar) and (display: grid)"));
        // Mixing `and` and `or` at one level without parens.
        assert!(!supports_condition("(display: grid) and (color: red) or (foo: bar)"));
        assert!(!supports_condition("(display: grid) or (color: red) and (foo: bar)"));
        // `not` applies to one in-parens only.
        assert!(!supports_condition("not not (display: grid)"));
        // Case-insensitive keywords.
        assert!(supports_condition("(display: grid) AND (color: red)"));
        assert!(supports_condition("(display: grid) Or (foo: bar)"));
        assert!(supports_condition("NOT (foo: bar)"));
        assert!(supports_condition("SeLeCtOr(div)"));
    }

    #[test]
    fn nesting() {
        assert!(supports_condition("((display: grid))"));
        assert!(supports_condition("((display: grid) or (foo: bar))"));
        // `not` of a true declaration, wrapped in parens.
        assert!(!supports_condition("(not (display: grid))"));
        assert!(supports_condition("(not (foo: bar))"));
        assert!(supports_condition("((display: grid) and (color: red)) or (foo: bar)"));
        assert!(!supports_condition("((display: grid)"));
        assert!(!supports_condition("(display: grid"));
        assert!(!supports_condition("(display: grid))"));
        assert!(!supports_condition("(display: grid)(color: red)"));
    }

    #[test]
    fn selector_fn() {
        assert!(supports_condition("selector(div)"));
        assert!(supports_condition("selector(div > span)"));
        assert!(supports_condition("selector(div, span)"));
        assert!(supports_condition("(display: grid) and selector(div)"));
        assert!(supports_condition("(selector(div))"));
        assert!(!supports_condition("selector()"));
        assert!(!supports_condition("selector(div > > span)"));
        assert!(!supports_condition("selector([)"));
    }

    #[test]
    fn invalid_forms() {
        assert!(!supports_condition("frobnicator(x)"));
        assert!(!supports_condition("(display: grid) frobnicator (color: red)"));
        // A combinator word inside a value's parens is not a
        // top-level combinator — but this value is invalid
        // for width anyway, so it is false on the value.
        assert!(!supports_condition("(width: calc(10px + 5px) and (height: 1px))"));
        // Unclosed quote in the value.
        assert!(!supports_condition("(font-family: \"abc)"));
        // A `)` inside a quoted value does not end it.
        assert!(supports_condition("(font-family: \"a)b\")"));
    }
}
