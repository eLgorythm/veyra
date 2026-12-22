//! `calc()` evaluation (M87) — pure Rust, no Boa, no I/O.
//!
//! The parser (`value.rs`) already turns `calc(100% - 20px)`
//! into `Function("calc", [Percentage(100), Keyword("-"),
//! Length(20, Px)])`; operators are `Keyword`s, parenthesised
//! groups are `CssValue::Group`, nested `calc()` is a nested
//! `Function`. This module is the ONLY place that understands
//! that shape: a recursive-descent evaluator with `+`/`-`/`*`/`/`
//! precedence (CSS Values 4).
//!
//! Two entry points share one parser, so validation and layout
//! can never disagree about what is well-formed:
//! - [`calc_type`] — type-check only (no context needed); used
//!   by `validate_value` (`veyra-style`).
//! - [`eval_calc`] — full evaluation to px, given the layout
//!   context (`resolve_length` in `veyra-layout` — the only
//!   place a `%` can get its base).
//!
//! Type rules (CSS Values 4 §10): `+`/`-` require both sides
//! `<length-percentage>`; `*` requires one side `<number>`;
//! `/` requires the right side `<number>` and non-zero; the
//! result is `<length-percentage>` if any `%` is involved, else
//! `<length>`. A bare number (`calc(0)`, `calc(2)`) is NOT a
//! length — the unitless-zero exception applies to `<number>`
//! tokens, not to calc results.
//!
//! Evaluation keeps percentages separate from px until the end
//! (`px` part + `pct` part), because the `%` base (`pct_base`)
//! is only known at layout time. A `%` with no base is
//! unresolvable (`None`), never silently 0.
//!
//! Negative results are returned as-is: M87 invents no new
//! clamping — a negative calc behaves like a negative plain
//! length (callers already `.max(0.0)` where the spec wants
//! clamping).

use crate::value::{CssValue, LengthUnit};

/// The type of a calc sub-expression, after collapsing
/// `<percentage>` into `<length-percentage>` (the distinction
/// never changes validity: `*`/`/` only care about `<number>`
/// vs not, `+`/`-` accept both).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalcType {
    Number,
    Length,
    LengthPercentage,
}

/// Layout context for evaluation — the same inputs
/// `resolve_length` already takes.
#[derive(Debug, Clone, Copy)]
pub struct CalcContext {
    pub font_size: f32,
    pub root_font_size: f32,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub pct_base: Option<f32>,
}

/// A calc sub-expression value: either a bare number, or a
/// length/percentage sum kept as (`px` part, `%` part).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Val {
    Num(f64),
    Lp { px: f32, pct: f32, has_pct: bool },
}

impl Val {
    fn ty(&self) -> CalcType {
        match self {
            Val::Num(_) => CalcType::Number,
            Val::Lp { has_pct, .. } => {
                if *has_pct {
                    CalcType::LengthPercentage
                } else {
                    CalcType::Length
                }
            }
        }
    }
}

/// Type-check a calc argument list (the `args` of
/// `Function("calc", args)`): `Some(type)` iff the expression
/// is well-formed AND its result is a length or a
/// length-percentage. `None` for a bare number, a type error,
/// or a syntax error.
pub fn calc_type(args: &[CssValue]) -> Option<CalcType> {
    let mut p = Parser { args, pos: 0, ctx: None, depth: 0 };
    let v = p.parse_sum()?;
    if p.pos != args.len() {
        return None;
    }
    match v.ty() {
        CalcType::Number => None,
        ty => Some(ty),
    }
}

/// Shorthand for `calc_type(args).is_some()` — the
/// `<length-percentage>` check `validate_value` needs.
pub fn calc_is_length_percentage(args: &[CssValue]) -> bool {
    calc_type(args).is_some()
}

/// Evaluate a calc argument list to px. `None` iff the
/// expression is invalid (syntax/type error, division by
/// zero, `%` with no base, unknown unit) or its result is a
/// bare number.
pub fn eval_calc(args: &[CssValue], ctx: &CalcContext) -> Option<f32> {
    let mut p = Parser {
        args,
        pos: 0,
        ctx: Some(*ctx),
        depth: 0,
    };
    let v = p.parse_sum()?;
    if p.pos != args.len() {
        return None;
    }
    match v {
        Val::Num(_) => None,
        Val::Lp { px, pct, .. } => {
            if pct == 0.0 {
                Some(px)
            } else {
                let base = ctx.pct_base?;
                Some(px + pct * base / 100.0)
            }
        }
    }
}

/// Recursive-descent parser over a flat `Function("calc")`
/// argument list. `ctx` is `None` for type-checking (length
/// units are not converted, only their types matter).
/// M203 A200-H19: maximum calc nesting (groups, nested
/// `calc()`, unary-sign chains). The value parser already caps
/// parsed values; this also bounds programmatically built or
/// var-substituted argument lists.
pub const MAX_CALC_DEPTH: usize = 128;

struct Parser<'a> {
    args: &'a [CssValue],
    pos: usize,
    ctx: Option<CalcContext>,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a CssValue> {
        self.args.get(self.pos)
    }

    fn is_op(&self, op: &str) -> bool {
        matches!(self.peek(), Some(CssValue::Keyword(k)) if k == op)
    }

    /// `sum := product (("+" | "-") product)*`
    fn parse_sum(&mut self) -> Option<Val> {
        let mut left = self.parse_product()?;
        loop {
            let op = if self.is_op("+") {
                '+'
            } else if self.is_op("-") {
                '-'
            } else {
                break;
            };
            self.pos += 1;
            let right = self.parse_product()?;
            left = match (left, right) {
                (Val::Lp { px: a, pct: b, has_pct: h1 }, Val::Lp { px: c, pct: d, has_pct: h2 }) => {
                    let (px, pct) = if op == '+' { (a + c, b + d) } else { (a - c, b - d) };
                    Val::Lp { px, pct, has_pct: h1 || h2 }
                }
                // A pure-number sub-expression (`(2 + 3)`) is
                // a valid number — it just cannot be added to
                // a length at the top level (the `_` arm).
                (Val::Num(a), Val::Num(b)) => {
                    Val::Num(if op == '+' { a + b } else { a - b })
                }
                // `calc(10px + 0)` / `calc(2 + 3px)`: a number
                // is not a <length-percentage>.
                _ => return None,
            };
        }
        Some(left)
    }

    /// `product := unary (("*" | "/") unary)*`
    fn parse_product(&mut self) -> Option<Val> {
        let mut left = self.parse_unary()?;
        loop {
            let op = if self.is_op("*") {
                '*'
            } else if self.is_op("/") {
                '/'
            } else {
                break;
            };
            self.pos += 1;
            let right = self.parse_unary()?;
            left = match (left, right) {
                (Val::Num(a), Val::Lp { px, pct, has_pct }) => {
                    // `2 / 10px` is a type error; only `*`
                    // scales a length-percentage by a number.
                    if op != '*' {
                        return None;
                    }
                    Val::Lp {
                        px: px * a as f32,
                        pct: pct * a as f32,
                        has_pct,
                    }
                }
                (Val::Lp { px, pct, has_pct }, Val::Num(b)) => {
                    if op == '*' {
                        Val::Lp {
                            px: px * b as f32,
                            pct: pct * b as f32,
                            has_pct,
                        }
                    } else {
                        if b == 0.0 {
                            return None;
                        }
                        Val::Lp { px: px / b as f32, pct: pct / b as f32, has_pct }
                    }
                }
                (Val::Num(a), Val::Num(b)) => {
                    if op == '*' {
                        Val::Num(a * b)
                    } else {
                        if b == 0.0 {
                            return None;
                        }
                        Val::Num(a / b)
                    }
                }
                // `*`/`/` with two length-percentages, or `/`
                // by a length-percentage, is a type error.
                _ => return None,
            };
        }
        Some(left)
    }

    /// `unary := ("-" | "+") unary | primary`
    fn parse_unary(&mut self) -> Option<Val> {
        if self.depth > MAX_CALC_DEPTH {
            return None;
        }
        if self.is_op("-") {
            self.pos += 1;
            self.depth += 1;
            let v = self.parse_unary();
            self.depth -= 1;
            let v = v?;
            return Some(match v {
                Val::Num(n) => Val::Num(-n),
                Val::Lp { px, pct, has_pct } => Val::Lp { px: -px, pct: -pct, has_pct },
            });
        }
        if self.is_op("+") {
            self.pos += 1;
            self.depth += 1;
            let v = self.parse_unary();
            self.depth -= 1;
            return v;
        }
        self.parse_primary()
    }

    /// `primary := number | length | percentage | "(" sum ")" |
    /// "calc(" sum ")"`
    fn parse_primary(&mut self) -> Option<Val> {
        let v = self.peek()?.clone();
        match v {
            CssValue::Number(n) => {
                self.pos += 1;
                Some(Val::Num(n))
            }
            CssValue::Percentage(p) => {
                self.pos += 1;
                Some(Val::Lp { px: 0.0, pct: p as f32, has_pct: true })
            }
            CssValue::Length(n, unit) => {
                self.pos += 1;
                self.length_to_val(n, &unit)
            }
            CssValue::Group(inner) => {
                self.pos += 1;
                let mut sub = Parser { args: &inner, pos: 0, ctx: self.ctx, depth: self.depth + 1 };
                let v = sub.parse_sum()?;
                if sub.pos != inner.len() {
                    return None;
                }
                Some(v)
            }
            CssValue::Function(name, inner) if name == "calc" => {
                self.pos += 1;
                let mut sub = Parser { args: &inner, pos: 0, ctx: self.ctx, depth: self.depth + 1 };
                let v = sub.parse_sum()?;
                if sub.pos != inner.len() {
                    return None;
                }
                Some(v)
            }
            // `min()`/`max()`/`clamp()` (Tier 2), `var()` (must
            // be resolved before layout), anything else: not a
            // calc term.
            _ => None,
        }
    }

    /// Convert one length term to a `Val`. With `ctx == None`
    /// (type-checking) the px value is a dummy 0.0 — only the
    /// type (`Length` vs `LengthPercentage`) is observed.
    fn length_to_val(&self, n: f64, unit: &LengthUnit) -> Option<Val> {
        // `%` as a `Length(Percent)` (defensive: the parser
        // produces `Percentage` for `100%`, but `resolve_length`
        // accepts the form too).
        if *unit == LengthUnit::Percent {
            return Some(Val::Lp { px: 0.0, pct: n as f32, has_pct: true });
        }
        if matches!(unit, LengthUnit::Other(_)) {
            return None;
        }
        let ctx = self.ctx.unwrap_or(CalcContext {
            font_size: 0.0,
            root_font_size: 0.0,
            viewport_width: 0.0,
            viewport_height: 0.0,
            pct_base: None,
        });
        let px = match unit {
            LengthUnit::Px => n as f32,
            LengthUnit::Em => n as f32 * ctx.font_size,
            LengthUnit::Rem => n as f32 * ctx.root_font_size,
            LengthUnit::Vw => n as f32 * ctx.viewport_width / 100.0,
            LengthUnit::Vh => n as f32 * ctx.viewport_height / 100.0,
            LengthUnit::Vmin => n as f32 * ctx.viewport_width.min(ctx.viewport_height) / 100.0,
            LengthUnit::Vmax => n as f32 * ctx.viewport_width.max(ctx.viewport_height) / 100.0,
            LengthUnit::Pt => n as f32 * 96.0 / 72.0,
            LengthUnit::Pc => n as f32 * 16.0,
            LengthUnit::In => n as f32 * 96.0,
            LengthUnit::Cm => n as f32 * 96.0 / 2.54,
            LengthUnit::Mm => n as f32 * 96.0 / 25.4,
            LengthUnit::Q => n as f32 * 96.0 / 101.6,
            // Same approximation as `resolve_length`: ch/ex
            // need a font; use half an em.
            LengthUnit::Ch | LengthUnit::Ex => n as f32 * ctx.font_size * 0.5,
            // M228: cq units are rewritten to px at computed-value
            // time (container known there); reaching calc means no
            // container context — spec fallback is small viewport.
            LengthUnit::Cqw | LengthUnit::Cqi => n as f32 * ctx.viewport_width / 100.0,
            LengthUnit::Cqh | LengthUnit::Cqb => n as f32 * ctx.viewport_height / 100.0,
            LengthUnit::Cqmin => n as f32 * ctx.viewport_width.min(ctx.viewport_height) / 100.0,
            LengthUnit::Cqmax => n as f32 * ctx.viewport_width.max(ctx.viewport_height) / 100.0,
            LengthUnit::Percent | LengthUnit::Other(_) => unreachable!(),
        };
        Some(Val::Lp { px, pct: 0.0, has_pct: false })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::CssValue;

    fn ctx() -> CalcContext {
        CalcContext {
            font_size: 16.0,
            root_font_size: 20.0,
            viewport_width: 800.0,
            viewport_height: 600.0,
            pct_base: Some(200.0),
        }
    }

    fn no_base() -> CalcContext {
        CalcContext { pct_base: None, ..ctx() }
    }

    /// Parse a `calc(...)` value the way a stylesheet would
    /// and return its argument list.
    fn calc_args(src: &str) -> Vec<CssValue> {
        match CssValue::parse(src) {
            CssValue::Function(name, args) => {
                assert_eq!(name, "calc", "{src}");
                args
            }
            other => panic!("{src} did not parse as a calc function: {other:?}"),
        }
    }

    fn eval(src: &str) -> Option<f32> {
        eval_calc(&calc_args(src), &ctx())
    }

    // §0.2 — the parse shape the plan relies on: operators are
    // `Keyword`s, terms are typed values.
    #[test]
    fn parse_shape_terms_and_operator_keywords() {
        assert_eq!(
            calc_args("calc(100% - 20px)"),
            vec![
                CssValue::Percentage(100.0),
                CssValue::Keyword("-".to_string()),
                CssValue::Length(20.0, LengthUnit::Px),
            ]
        );
        assert_eq!(
            calc_args("calc(1px + 1px)"),
            vec![
                CssValue::Length(1.0, LengthUnit::Px),
                CssValue::Keyword("+".to_string()),
                CssValue::Length(1.0, LengthUnit::Px),
            ]
        );
    }

    // §0.2 — the whitespace accident: `-20px` tokenizes as a
    // SIGNED length, so `calc(100%-20px)` has two terms and NO
    // operator — invalid, exactly as the spec demands.
    #[test]
    fn missing_whitespace_around_minus_is_invalid() {
        assert_eq!(
            calc_args("calc(100%-20px)"),
            vec![
                CssValue::Percentage(100.0),
                CssValue::Length(-20.0, LengthUnit::Px),
            ]
        );
        assert!(eval("calc(100%-20px)").is_none());
        assert!(eval("calc(100% -20px)").is_none());
        assert!(calc_type(&calc_args("calc(100%-20px)")).is_none());
    }

    #[test]
    fn basic_add_subtract_with_percent_base() {
        assert_eq!(eval("calc(100% - 20px)"), Some(180.0));
        assert_eq!(eval("calc(50% + 10px)"), Some(110.0));
        assert_eq!(eval("calc(10px + 5px)"), Some(15.0));
        assert_eq!(eval("calc(10px - 20px)"), Some(-10.0));
    }

    #[test]
    fn percent_without_base_is_unresolvable_not_zero() {
        let args = calc_args("calc(100% - 20px)");
        assert!(eval_calc(&args, &no_base()).is_none());
        // A pure-px calc does not need the base.
        assert_eq!(
            eval_calc(&calc_args("calc(10px + 5px)"), &no_base()),
            Some(15.0)
        );
    }

    #[test]
    fn multiply_divide_require_numbers() {
        assert_eq!(eval("calc(10px * 2)"), Some(20.0));
        assert_eq!(eval("calc(2 * 10px)"), Some(20.0));
        assert_eq!(eval("calc(16px / 2)"), Some(8.0));
        assert_eq!(eval("calc(50% * 2)"), Some(200.0));
        assert_eq!(eval("calc(50% / 2)"), Some(50.0));
        assert!(eval("calc(10px * 1px)").is_none());
        assert!(eval("calc(10px / 1px)").is_none());
        assert!(eval("calc(2 / 10px)").is_none());
        assert!(eval("calc(1px / 0)").is_none());
        assert!(eval("calc(10px / 0px)").is_none());
    }

    #[test]
    fn precedence_and_grouping() {
        // `*` binds tighter than `+`.
        assert_eq!(eval("calc(10px + 5px * 2)"), Some(20.0));
        // Parentheses beat precedence.
        assert_eq!(eval("calc((10px + 5px) * 2)"), Some(30.0));
        assert_eq!(eval("calc(10px * (2 + 3))"), Some(50.0));
        // Nested calc() is a primary.
        assert_eq!(eval("calc(calc(10px + 5px) * 2)"), Some(30.0));
        assert_eq!(eval("calc(10px + calc(5px * 2))"), Some(20.0));
    }

    #[test]
    fn unary_minus_and_single_term() {
        assert_eq!(eval("calc(-10px)"), Some(-10.0));
        assert_eq!(eval("calc(10px + -5px)"), Some(5.0));
        assert_eq!(eval("calc(-(10px + 5px))"), Some(-15.0));
        assert_eq!(eval("calc(10px)"), Some(10.0));
        assert_eq!(eval("calc(50%)"), Some(100.0));
    }

    #[test]
    fn relative_and_viewport_units() {
        assert_eq!(eval("calc(2em + 10px)"), Some(42.0));
        assert_eq!(eval("calc(2rem + 10px)"), Some(50.0));
        assert_eq!(eval("calc(10vw + 10px)"), Some(90.0));
        assert_eq!(eval("calc(10vh - 10px)"), Some(50.0));
        assert_eq!(eval("calc(1in + 4px)"), Some(100.0));
    }

    #[test]
    fn syntax_errors_are_invalid() {
        assert!(eval("calc()").is_none());
        assert!(eval("calc(1px +)").is_none());
        assert!(eval("calc(100% - )").is_none());
        assert!(eval("calc(10px 20px)").is_none());
        assert!(eval("calc(10px $ 5px)").is_none());
        assert!(eval("calc(10px + 5px 20px)").is_none());
        // Unbalanced / extra parens are TOLERATED (CSS Syntax
        // closes open constructs at EOF; the old depth-counting
        // parser behaved identically) — a pre-existing parser
        // leniency, not a calc rule.
        assert_eq!(eval("calc((10px + 5px)"), Some(15.0));
        assert_eq!(eval("calc(10px + 5px))"), Some(15.0));
    }

    #[test]
    fn type_errors_are_invalid() {
        // A bare number is not a length.
        assert!(eval("calc(0)").is_none());
        assert!(eval("calc(2)").is_none());
        assert!(calc_type(&calc_args("calc(0)")).is_none());
        // Number + length mixes.
        assert!(eval("calc(10px + 0)").is_none());
        assert!(eval("calc(2 + 3px)").is_none());
        // Unknown unit.
        assert!(eval("calc(10foo + 5px)").is_none());
        // min()/max() are Tier 2, not calc terms.
        assert!(eval("calc(min(10px, 20px))").is_none());
    }

    // M203 A200-H19: a 50k unary-sign chain and 50k nested
    // calc() are invalid, not a stack overflow.
    #[test]
    fn deeply_nested_calc_is_capped_not_crashing() {
        let signs = format!("calc({}1px)", "- ".repeat(50_000));
        assert!(eval(&signs).is_none());
        let nested = format!("{}1px{}", "calc(".repeat(50_000), ")".repeat(50_000));
        // The value parser caps the nesting first; evaluation of
        // the capped value is invalid rather than crashing.
        assert!(eval(&nested).is_none());
        assert_eq!(eval("calc(-(-(-(1px))))"), Some(-1.0));
    }

    #[test]
    fn type_check_distinguishes_length_from_mixed() {
        assert_eq!(
            calc_type(&calc_args("calc(10px + 5px)")),
            Some(CalcType::Length)
        );
        assert_eq!(
            calc_type(&calc_args("calc(100% - 20px)")),
            Some(CalcType::LengthPercentage)
        );
        assert_eq!(
            calc_type(&calc_args("calc(50%)")),
            Some(CalcType::LengthPercentage)
        );
        assert!(calc_is_length_percentage(&calc_args(
            "calc(10px * 2)"
        )));
        assert!(!calc_is_length_percentage(&calc_args(
            "calc(10px * 1px)"
        )));
    }

}
