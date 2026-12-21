//! `CSS.supports()` (Tier 1) — M87, full condition grammar M147;
//! `CSS.escape()` — M194.
//!
//! The `CSS` global is a plain object with two methods,
//! `supports` and `escape`.
//! The logic is a pure function over strings
//! (`css_supports_property_value` / `css_supports_condition`)
//! so it is unit-tested without a Boa runtime; the binding
//! is a thin wrapper that coerces arguments to strings and
//! never throws (a missing argument reads as `""` and
//! returns `false`).
//!
//! Two forms (CSS Conditional 3 §3.2):
//! - `CSS.supports(property, value)`: the property name must
//!   be known (`PropertyId::from_name` — unknown → false) and
//!   the value must parse AND validate for that property.
//!   Custom properties (`--x`) validate any value.
//! - `CSS.supports(conditionText)`: the full condition
//!   grammar (M147) — declarations, `and` / `or` / `not`,
//!   nested parens, `selector(...)`. The evaluator is shared
//!   with the `@supports` rule compiler
//!   (`veyra_style::supports_condition`); a bare `prop: value`
//!   without parens, an unknown function, or unbalanced input
//!   is `false`.
//!
//! No statics, no `OnceLock` (M41/M42 isolation); the `CSS`
//! object is built fresh per runtime in `install_css`.

use boa_engine::{js_string, Context, JsObject, JsValue as BoaValue};
use veyra_css::CssValue;
use veyra_style::{supports_condition, validate_value, PropertyId};

use crate::bindings::{arg_string, js_str, set_method, type_error};
use crate::runtime::{boa_error_to_js, HostState};
use std::cell::RefCell;
use std::rc::Rc;

/// Install the `CSS` global. Called from `install_globals`
/// after `crypto` and before `xhr` (install-order comment in
/// `bindings.rs` updated accordingly).
pub(crate) fn install_css(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), crate::runtime::JsError> {
    let css = JsObject::with_object_proto(ctx.intrinsics());
    set_method(&css, ctx, state, "supports", 1, |_this, args, _state, ctx| {
        Ok(BoaValue::from(css_supports(args, ctx)))
    });
    // `CSS.escape(ident)` (M194, CSSOM serialize-an-identifier):
    // the argument is REQUIRED — zero args throw `TypeError`
    // (WebIDL), unlike `supports` which never throws here.
    set_method(&css, ctx, state, "escape", 1, |_this, args, _state, ctx| {
        if args.is_empty() {
            return Err(type_error(
                "CSS.escape requires 1 argument, but only 0 present",
            ));
        }
        let ident = arg_string(args, 0, ctx)?;
        Ok(js_str(&css_escape(&ident)))
    });
    let global = ctx.global_object();
    global
        .set(js_string!("CSS"), css, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

/// `CSS.supports(...)` dispatch: 0 args → false; 1 arg → the
/// condition-text form; 2+ args → the (property, value) form
/// (extra arguments ignored, as WebIDL does).
fn css_supports(args: &[BoaValue], ctx: &mut Context) -> bool {
    match args.len() {
        0 => false,
        1 => css_supports_condition(&arg_or_empty(args, 0, ctx)),
        _ => css_supports_property_value(
            &arg_or_empty(args, 0, ctx),
            &arg_or_empty(args, 1, ctx),
        ),
    }
}

fn arg_or_empty(args: &[BoaValue], i: usize, ctx: &mut Context) -> String {
    arg_string(args, i, ctx).unwrap_or_default()
}

/// `CSS.supports(property, value)` — pure function.
pub(crate) fn css_supports_property_value(property: &str, value: &str) -> bool {
    let id = PropertyId::from_name(property);
    // `from_name` returns `PropertyId::Unknown` for an unknown
    // name, and `validate_value` returns false for `Unknown`.
    validate_value(&id, &CssValue::parse(value))
}

/// `CSS.escape(ident)` — pure function (CSSOM §serialize an
/// identifier): NULL becomes U+FFFD; control characters and
/// a leading digit (or a digit after a leading `-`) escape as
/// a code point (`\1f ` shape); a lone `-` and any other
/// non-name character escape as a character (`\.` shape);
/// name characters (`-`, `_`, digits, letters, >= U+0080)
/// pass through. Input arrives lossy-decoded, so a lone
/// surrogate reads as U+FFFD (recorded deviation, M194 eval).
pub(crate) fn css_escape(ident: &str) -> String {
    let chars: Vec<char> = ident.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let cp = c as u32;
        if cp == 0 {
            out.push('\u{fffd}');
        } else if (0x01..=0x1f).contains(&cp)
            || cp == 0x7f
            || (i == 0 && c.is_ascii_digit())
            || (i == 1 && c.is_ascii_digit() && chars[0] == '-')
        {
            out.push_str(&format!("\\{cp:x} "));
        } else if i == 0 && c == '-' && chars.len() == 1 {
            out.push_str("\\-");
        } else if cp >= 0x80 || c == '-' || c == '_' || c.is_ascii_alphanumeric() {
            out.push(c);
        } else {
            out.push('\\');
            out.push(c);
        }
    }
    out
}

/// `CSS.supports(conditionText)` — pure function. The full
/// condition grammar, shared with the `@supports` compiler
/// (`veyra_style::supports_condition`, M147).
pub(crate) fn css_supports_condition(condition: &str) -> bool {
    supports_condition(condition)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_arg_form() {
        assert!(css_supports_property_value("width", "calc(1px + 1px)"));
        assert!(css_supports_property_value("width", "calc(100% - 20px)"));
        assert!(css_supports_property_value("width", "10px"));
        assert!(css_supports_property_value("width", "50%"));
        assert!(css_supports_property_value("WIDTH", "10px"));
        assert!(css_supports_property_value("--x", "anything at all"));
        assert!(!css_supports_property_value("width", "calc(1px +)"));
        assert!(!css_supports_property_value("width", "banana"));
        assert!(!css_supports_property_value("width", "calc(10px * 1px)"));
        assert!(!css_supports_property_value("nosuchprop", "1px"));
        assert!(!css_supports_property_value("", "10px"));
        assert!(!css_supports_property_value("width", ""));
        assert!(!css_supports_property_value("width", "1fr"));
        assert!(!css_supports_property_value("border-width", "calc(100% - 20px)"));
        assert!(css_supports_property_value("border-width", "calc(1px + 1px)"));
    }

    #[test]
    fn escape_identifier() {
        assert_eq!(css_escape(""), "");
        assert_eq!(css_escape("foo"), "foo");
        assert_eq!(css_escape("--x"), "--x");
        assert_eq!(css_escape("-"), "\\-");
        assert_eq!(css_escape("-1a"), "-\\31 a");
        assert_eq!(css_escape("1a"), "\\31 a");
        assert_eq!(css_escape("a.b:c"), "a\\.b\\:c");
        assert_eq!(css_escape("a b"), "a\\ b");
        assert_eq!(css_escape("\u{0}"), "\u{fffd}");
        assert_eq!(css_escape("\u{1f}"), "\\1f ");
        assert_eq!(css_escape("\u{7f}"), "\\7f ");
        assert_eq!(css_escape("caf\u{e9}"), "caf\u{e9}");
        assert_eq!(css_escape("_x-9"), "_x-9");
        assert_eq!(css_escape("#id"), "\\#id");
    }

    #[test]
    fn one_arg_form() {
        assert!(css_supports_condition("(width: calc(1px + 1px))"));
        assert!(css_supports_condition("(width: 10px) or (foo: bar)"));
        assert!(css_supports_condition("not (foo: bar)"));
        assert!(css_supports_condition("selector(div)"));
        assert!(!css_supports_condition("selector()"));
        assert!(!css_supports_condition("(display: grid) and (color: red) or (foo: bar)"));
        assert!(css_supports_condition("(width: 10px)"));
        assert!(css_supports_condition("  (width: 10px)  "));
        assert!(!css_supports_condition("(width: banana)"));
        assert!(!css_supports_condition("(width: calc(1px +))"));
        assert!(!css_supports_condition("width: 10px"));
        assert!(!css_supports_condition(""));
        assert!(!css_supports_condition("()"));
        assert!(!css_supports_condition("(width)"));
        assert!(!css_supports_condition("(width:)"));
        assert!(!css_supports_condition("(nosuchprop: 1px)"));
        assert!(!css_supports_condition("(width: 10px)(height: 20px)"));
        assert!(css_supports_condition("((width: 10px))"));
        assert!(!css_supports_condition("(width: 10px"));
        assert!(css_supports_condition("(width: 10px) and (height: 20px)"));
        assert!(css_supports_condition("((width: 10px) or (height: 20px))"));
        assert!(!css_supports_condition("(not (width: 10px))")); // not(true) = false
        // A combinator word INSIDE a value's parens is not a
        // top-level combinator — but this value is invalid
        // for width anyway, so it is false on the value.
        assert!(!css_supports_condition("(width: calc(10px + 5px) and (height: 1px))"));
    }
}
