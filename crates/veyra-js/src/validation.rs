//! Constraint validation (M237, WHATWG HTML §4.10.21): the
//! `ValidityState` flags, `willValidate` / `validationMessage` /
//! `checkValidity` / `reportValidity` / `setCustomValidity` on
//! button/input/select/textarea/fieldset/output, the form-level
//! static + interactive validation algorithms, and the submit-path
//! hook `form::request_submit` calls (honouring `novalidate` /
//! `formnovalidate`; `form.submit()` bypasses, per spec).
//!
//! Tier 1 honesty notes:
//! - `patternMismatch` compiles the pattern with Boa's own
//!   `RegExp` (flag `v`, anchored `^(?:…)$`) — no hand-written
//!   regex engine. A pattern that fails to compile imposes no
//!   constraint (spec).
//! - `tooLong` / `tooShort` use "value differs from the default"
//!   as the dirty-value-flag approximation (no dirty tracking in
//!   `InputState` yet): an over-long `value` ATTRIBUTE is not
//!   tooLong until script/user changes the value.
//! - `reportValidity` focuses the first invalid control; there
//!   is no validation bubble UI.
//! - `:valid` / `:invalid` (M252) match in veyra-dom's
//!   validity module from attributes + a live overlay this
//!   layer pushes (value/checked/files/custom/pattern).

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::ObjectInitializer;
use boa_engine::{Context, JsObject, JsString, JsValue as BoaValue};
use veyra_dom::{descendants_inclusive, parent_node, NodeRef};

use crate::bindings::{
    arg_string, define_accessor, ensure_input_state, focus_element, get_from_refs, input_type_of,
    js_bool, js_str, native_fn, set_method, set_to_string_tag, store_in_refs, this_node,
};
use crate::events::dispatch_js_event;
use crate::form::{
    attr, ensure_select_state, form_controls, has_attr, is_checked, option_value, options_of,
    owner_form, tag_of, tree_root,
};
use crate::runtime::HostState;

// ---------------------------------------------------------------------------
// Flags
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Validity {
    pub value_missing: bool,
    pub type_mismatch: bool,
    pub pattern_mismatch: bool,
    pub too_long: bool,
    pub too_short: bool,
    pub range_underflow: bool,
    pub range_overflow: bool,
    pub step_mismatch: bool,
    pub bad_input: bool,
    pub custom_error: bool,
}

impl Validity {
    pub fn valid(&self) -> bool {
        !self.value_missing
            && !self.type_mismatch
            && !self.pattern_mismatch
            && !self.too_long
            && !self.too_short
            && !self.range_underflow
            && !self.range_overflow
            && !self.step_mismatch
            && !self.bad_input
            && !self.custom_error
    }
}

const TEXT_TYPES: &[&str] = &["text", "search", "url", "tel", "email", "password"];
const READONLY_TYPES: &[&str] = &[
    "text", "search", "url", "tel", "email", "password", "date", "month", "week", "time",
    "datetime-local", "number",
];
const LENGTH_TYPES: &[&str] = TEXT_TYPES;
const PATTERN_TYPES: &[&str] = TEXT_TYPES;

/// The custom validity message set via `setCustomValidity`
/// ("" when none). Stored per node pointer in shared state so
/// every realm of the tab agrees.
pub(crate) fn custom_message(node: &NodeRef, state: &Rc<RefCell<HostState>>) -> String {
    let key = Rc::as_ptr(node) as usize;
    state
        .borrow()
        .shared
        .borrow()
        .custom_validity
        .get(&key)
        .cloned()
        .unwrap_or_default()
}

fn set_custom_message(node: &NodeRef, state: &Rc<RefCell<HostState>>, message: String) {
    let key = Rc::as_ptr(node) as usize;
    let shared = state.borrow().shared.clone();
    let mut shared = shared.borrow_mut();
    let on = !message.is_empty();
    if message.is_empty() {
        shared.custom_validity.remove(&key);
    } else {
        shared.custom_validity.insert(key, message);
    }
    drop(shared);
    veyra_dom::validity::set_custom_error(node, on);
    crate::bindings::bump_style_generation(state);
}

/// M252: recompute the overlay fields only this layer can
/// derive (pattern via Boa RegExp, select missing from
/// live selection) for one control.
pub(crate) fn refresh_overlay(
    ctx: &mut Context,
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
) {
    match tag_of(node).as_deref() {
        Some("input") => {
            let ty = input_type_of(node);
            if PATTERN_TYPES.contains(&ty.as_str()) {
                let value = ensure_input_state(node, state).value;
                let mismatch = match attr(node, "pattern") {
                    Some(pattern) if !value.is_empty() => {
                        Some(pattern_mismatch(ctx, &pattern, &value))
                    }
                    _ => Some(false),
                };
                veyra_dom::validity::set_pattern_mismatch(node, mismatch);
            }
        }
        Some("select") => refresh_select_overlay(node, state),
        _ => {}
    }
}

pub(crate) fn refresh_select_overlay(
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
) {
    let missing = select_value_missing(node, state);
    veyra_dom::validity::update_control(
        node,
        veyra_dom::validity::ControlState {
            select_missing: Some(missing),
            ..Default::default()
        },
    );
}

/// M252: refresh pattern/select overlay for every control
/// under `root` before a style read, so :valid never lies
/// about a pattern script has not touched yet.
pub(crate) fn refresh_overlay_tree(
    ctx: &mut Context,
    root: &NodeRef,
    state: &Rc<RefCell<HostState>>,
) {
    for node in descendants_inclusive(root) {
        match tag_of(&node).as_deref() {
            Some("input") if has_attr(&node, "pattern") => {
                refresh_overlay(ctx, &node, state)
            }
            Some("select") => refresh_select_overlay(&node, state),
            _ => {}
        }
    }
}

/// Disabled for validation purposes: own `disabled`, or a
/// disabled `<fieldset>` ancestor — except descendants of that
/// fieldset's first `<legend>` element child (spec).
fn effectively_disabled(node: &NodeRef) -> bool {
    if has_attr(node, "disabled") {
        return true;
    }
    let mut cur = parent_node(node);
    while let Some(p) = cur {
        if tag_of(&p).as_deref() == Some("fieldset") && has_attr(&p, "disabled") {
            let first_legend = p
                .borrow()
                .children
                .iter()
                .find(|c| tag_of(c).as_deref() == Some("legend"))
                .cloned();
            let in_legend = first_legend.as_ref().is_some_and(|legend| {
                let mut n = Some(node.clone());
                while let Some(x) = n {
                    if Rc::ptr_eq(&x, legend) {
                        return true;
                    }
                    n = parent_node(&x);
                }
                false
            });
            if !in_legend {
                return true;
            }
        }
        cur = parent_node(&p);
    }
    false
}

fn has_datalist_ancestor(node: &NodeRef) -> bool {
    let mut cur = parent_node(node);
    while let Some(p) = cur {
        if tag_of(&p).as_deref() == Some("datalist") {
            return true;
        }
        cur = parent_node(&p);
    }
    false
}

/// `willValidate`: the element is a candidate for constraint
/// validation (not barred). fieldset/output are always barred;
/// button reset/button types are barred; input hidden/reset/
/// button are barred; disabled (incl. fieldset) and applicable
/// readonly bar the rest.
pub(crate) fn will_validate(node: &NodeRef) -> bool {
    match tag_of(node).as_deref() {
        Some("input") => {
            let ty = input_type_of(node);
            if matches!(ty.as_str(), "hidden" | "reset" | "button") {
                return false;
            }
            if effectively_disabled(node) || has_datalist_ancestor(node) {
                return false;
            }
            if has_attr(node, "readonly") && READONLY_TYPES.contains(&ty.as_str()) {
                return false;
            }
            true
        }
        Some("select") => !effectively_disabled(node) && !has_datalist_ancestor(node),
        Some("textarea") => {
            !effectively_disabled(node)
                && !has_attr(node, "readonly")
                && !has_datalist_ancestor(node)
        }
        Some("button") => {
            let ty = attr(node, "type").unwrap_or_default().to_ascii_lowercase();
            !matches!(ty.as_str(), "reset" | "button") && !effectively_disabled(node)
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Value parsing helpers
// ---------------------------------------------------------------------------

fn parse_non_negative_int(raw: &str) -> Option<usize> {
    let t = raw.trim();
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse().ok()
}

fn parse_finite(raw: &str) -> Option<f64> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    match t.parse::<f64>() {
        Ok(n) if n.is_finite() => Some(n),
        _ => None,
    }
}

/// Days since 1970-01-01 for a valid YYYY-MM-DD (Howard
/// Hinnant's civil algorithm), `None` when malformed or the
/// month/day is out of range.
fn parse_date_days(raw: &str) -> Option<i64> {
    let mut it = raw.split('-');
    let y: i64 = it.next()?.parse().ok()?;
    let m: i64 = it.next()?.parse().ok()?;
    let d: i64 = it.next()?.parse().ok()?;
    if it.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) || y < 1 {
        return None;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let dim = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if d > dim[(m - 1) as usize] {
        return None;
    }
    let yy = if m <= 2 { y - 1 } else { y };
    let era = if yy >= 0 { yy } else { yy - 399 } / 400;
    let yoe = yy - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146097 + doe - 719468)
}

/// Seconds since midnight for HH:MM[:SS[.fff]].
fn parse_time_seconds(raw: &str) -> Option<f64> {
    let mut it = raw.split(':');
    let h: f64 = it.next()?.parse().ok()?;
    let m: f64 = it.next()?.parse().ok()?;
    let s: f64 = match it.next() {
        Some(sec) => sec.parse().ok()?,
        None => 0.0,
    };
    if it.next().is_some() || !(0.0..24.0).contains(&h) || !(0.0..60.0).contains(&m) || !(0.0..60.0).contains(&s) {
        return None;
    }
    Some(h * 3600.0 + m * 60.0 + s)
}

/// Months since year 0 for YYYY-MM.
fn parse_month_index(raw: &str) -> Option<i64> {
    let mut it = raw.split('-');
    let y: i64 = it.next()?.parse().ok()?;
    let m: i64 = it.next()?.parse().ok()?;
    if it.next().is_some() || !(1..=12).contains(&m) || y < 1 {
        return None;
    }
    Some(y * 12 + (m - 1))
}

/// A comparable scalar for the range/step constraints of the
/// date/time family, in the type's step unit (days / seconds /
/// months). `week` compares as (year*53+week) — ordering only,
/// no step check. `datetime-local` is days*86400+seconds.
fn temporal_scalar(ty: &str, raw: &str) -> Option<f64> {
    match ty {
        "date" => parse_date_days(raw).map(|d| d as f64),
        "time" => parse_time_seconds(raw),
        "month" => parse_month_index(raw).map(|m| m as f64),
        "week" => {
            let (y, w) = raw.split_once("-W")?;
            let y: i64 = y.parse().ok()?;
            let w: i64 = w.parse().ok()?;
            if y < 1 || !(1..=53).contains(&w) {
                return None;
            }
            Some((y * 53 + w) as f64)
        }
        "datetime-local" => {
            let (date, time) = raw.split_once(['T', ' '])?;
            Some(parse_date_days(date)? as f64 * 86400.0 + parse_time_seconds(time)?)
        }
        _ => None,
    }
}

fn valid_email(value: &str) -> bool {
    // WHATWG's deliberately simple email grammar.
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    if local.is_empty()
        || !local.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b'.' | b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'/' | b'=' | b'?' | b'^' | b'_' | b'`' | b'{' | b'|' | b'}' | b'~')
        })
    {
        return false;
    }
    if domain.is_empty() || domain.len() > 253 {
        return false;
    }
    domain.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    })
}

fn valid_absolute_url(value: &str) -> bool {
    if value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    // Must carry a scheme (absolute URL); parse_url resolves
    // the rest. A bare "example.com" has no scheme colon
    // before any '/', '?' or '#'.
    let Some(colon) = value.find(':') else {
        return false;
    };
    let scheme = &value[..colon];
    if scheme.is_empty()
        || !scheme.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
        || !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return false;
    }
    veyra_core::parse_url(value).is_ok()
}

/// `patternMismatch` via Boa's RegExp, flag `v`, implicitly
/// anchored. Compile failure (invalid pattern) imposes no
/// constraint, per spec.
fn pattern_mismatch(
    ctx: &mut Context,
    pattern: &str,
    value: &str,
) -> bool {
    let global = ctx.global_object();
    let Ok(ctor) = global.get(JsString::from("RegExp"), ctx) else {
        return false;
    };
    let Some(ctor) = ctor.as_object() else {
        return false;
    };
    let source = format!("^(?:{pattern})$");
    let Ok(re) = ctor.construct(&[js_str(&source), js_str("v")], None, ctx) else {
        return false;
    };
    let Ok(test) = re.get(JsString::from("test"), ctx) else {
        return false;
    };
    let Some(test) = test.as_object() else {
        return false;
    };
    match test.call(&BoaValue::from(re), &[js_str(value)], ctx) {
        Ok(v) => !v.to_boolean(),
        Err(_) => false,
    }
}

// ---------------------------------------------------------------------------
// The constraint computation
// ---------------------------------------------------------------------------

fn radio_group(node: &NodeRef) -> Vec<NodeRef> {
    let name = attr(node, "name").unwrap_or_default();
    if name.is_empty() {
        return vec![node.clone()];
    }
    let owner = owner_form(node);
    let root = tree_root(node);
    descendants_inclusive(&root)
        .into_iter()
        .filter(|n| {
            tag_of(n).as_deref() == Some("input")
                && input_type_of(n) == "radio"
                && attr(n, "name").as_deref() == Some(name.as_str())
                && match (&owner, owner_form(n)) {
                    (Some(a), Some(b)) => Rc::ptr_eq(a, &b),
                    (None, None) => true,
                    _ => false,
                }
        })
        .collect()
}

fn select_value_missing(node: &NodeRef, state: &Rc<RefCell<HostState>>) -> bool {
    if !has_attr(node, "required") {
        return false;
    }
    let options = options_of(node);
    let selected = ensure_select_state(node, state);
    if has_attr(node, "multiple") {
        return selected.is_empty();
    }
    match selected.first() {
        None => true,
        // The placeholder label option: the first option child
        // whose value is the empty string.
        Some(&i) => {
            i == 0
                && options
                    .first()
                    .is_some_and(|o| option_value(o).is_empty())
        }
    }
}

/// Compute every flag for one control. `ctx` is only needed
/// for the pattern RegExp; the submit path has one.
pub(crate) fn compute_validity(
    ctx: &mut Context,
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
) -> Validity {
    let mut v = Validity::default();
    v.custom_error = !custom_message(node, state).is_empty();
    match tag_of(node).as_deref() {
        Some("input") => {
            let ty = input_type_of(node);
            let required = has_attr(node, "required");
            let st = ensure_input_state(node, state);
            let value = st.value.clone();
            match ty.as_str() {
                "checkbox" => {
                    v.value_missing = required && !st.checked;
                }
                "radio" => {
                    let group = radio_group(node);
                    let group_required = group.iter().any(|n| has_attr(n, "required"));
                    let any_checked = group.iter().any(|n| is_checked(n, state));
                    v.value_missing = group_required && !any_checked;
                }
                "file" => {
                    v.value_missing = required && st.files.is_empty();
                }
                "hidden" | "submit" | "image" | "reset" | "button" | "range" | "color" => {}
                _ => {
                    v.value_missing = required && value.is_empty();
                }
            }
            if !value.is_empty() {
                match ty.as_str() {
                    "email" => {
                        v.type_mismatch = if has_attr(node, "multiple") {
                            value
                                .split(',')
                                .any(|part| !valid_email(part.trim()))
                        } else {
                            !valid_email(&value)
                        };
                    }
                    "url" => v.type_mismatch = !valid_absolute_url(&value),
                    _ => {}
                }
                if PATTERN_TYPES.contains(&ty.as_str()) {
                    if let Some(pattern) = attr(node, "pattern") {
                        v.pattern_mismatch = pattern_mismatch(ctx, &pattern, &value);
                    }
                }
            }
            if LENGTH_TYPES.contains(&ty.as_str()) {
                length_flags(node, &value, &st.default_value, &mut v);
            }
            numeric_flags(node, &ty, &value, &mut v);
        }
        Some("textarea") => {
            let st = ensure_input_state(node, state);
            v.value_missing = has_attr(node, "required") && st.value.is_empty();
            length_flags(node, &st.value, &st.default_value, &mut v);
        }
        Some("select") => {
            v.value_missing = select_value_missing(node, state);
        }
        _ => {}
    }
    v
}

fn length_flags(node: &NodeRef, value: &str, default_value: &str, v: &mut Validity) {
    // Dirty-value approximation (see module docs).
    if value == default_value {
        return;
    }
    let len = value.encode_utf16().count();
    if let Some(max) = attr(node, "maxlength").and_then(|a| parse_non_negative_int(&a)) {
        v.too_long = len > max;
    }
    if let Some(min) = attr(node, "minlength").and_then(|a| parse_non_negative_int(&a)) {
        v.too_short = !value.is_empty() && len < min;
    }
}

fn numeric_flags(node: &NodeRef, ty: &str, value: &str, v: &mut Validity) {
    let is_number = matches!(ty, "number" | "range");
    let is_temporal = matches!(ty, "date" | "month" | "week" | "time" | "datetime-local");
    if !is_number && !is_temporal {
        return;
    }
    if value.is_empty() {
        return;
    }
    let scalar = if is_number {
        parse_finite(value)
    } else {
        temporal_scalar(ty, value)
    };
    let Some(scalar) = scalar else {
        v.bad_input = true;
        return;
    };
    let bound = |name: &str| -> Option<f64> {
        let raw = attr(node, name)?;
        if is_number {
            parse_finite(&raw)
        } else {
            temporal_scalar(ty, &raw)
        }
    };
    let min = bound("min");
    let max = bound("max");
    if let Some(min) = min {
        v.range_underflow = scalar < min;
    }
    if let Some(max) = max {
        v.range_overflow = scalar > max;
    }
    // Step. `step="any"` disables; an unparseable/non-positive
    // step falls back to the type's default step.
    let step_attr = attr(node, "step").unwrap_or_default();
    if step_attr.eq_ignore_ascii_case("any") || ty == "week" {
        return;
    }
    let default_step = match ty {
        "time" | "datetime-local" => 60.0,
        _ => 1.0,
    };
    let step = parse_finite(&step_attr)
        .filter(|s| *s > 0.0)
        .unwrap_or(default_step);
    let base = min.unwrap_or(match ty {
        "date" | "datetime-local" => 0.0, // 1970-01-01 in days
        "month" => parse_month_index("1970-01").unwrap_or(0) as f64,
        _ => 0.0,
    });
    let steps = (scalar - base) / step;
    v.step_mismatch = (steps - steps.round()).abs() > 1e-9;
}

/// The `validationMessage` for one control: the custom message
/// wins; a barred control otherwise reads ""; a candidate that
/// satisfies its constraints reads "".
pub(crate) fn validation_message(
    ctx: &mut Context,
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
) -> String {
    let custom = custom_message(node, state);
    if !custom.is_empty() {
        return custom;
    }
    if !will_validate(node) {
        return String::new();
    }
    let v = compute_validity(ctx, node, state);
    if v.valid() {
        return String::new();
    }
    let ty = input_type_of(node);
    if v.value_missing {
        return match (tag_of(node).as_deref(), ty.as_str()) {
            (Some("select"), _) => "Please select an item in the list.".into(),
            (_, "checkbox") => "Please check this box if you want to proceed.".into(),
            (_, "radio") => "Please select one of these options.".into(),
            (_, "file") => "Please select a file.".into(),
            _ => "Please fill out this field.".into(),
        };
    }
    if v.type_mismatch {
        return if ty == "email" {
            "Please enter an email address.".into()
        } else {
            "Please enter a URL.".into()
        };
    }
    if v.pattern_mismatch {
        return "Please match the requested format.".into();
    }
    if v.too_long {
        let max = attr(node, "maxlength").unwrap_or_default();
        return format!(
            "Please shorten this text to {max} characters or less."
        );
    }
    if v.too_short {
        let min = attr(node, "minlength").unwrap_or_default();
        return format!(
            "Please lengthen this text to {min} characters or more."
        );
    }
    if v.range_underflow {
        return format!(
            "Value must be greater than or equal to {}.",
            attr(node, "min").unwrap_or_default()
        );
    }
    if v.range_overflow {
        return format!(
            "Value must be less than or equal to {}.",
            attr(node, "max").unwrap_or_default()
        );
    }
    if v.step_mismatch {
        return "Please enter a valid value.".into();
    }
    if v.bad_input {
        return match ty.as_str() {
            "number" => "Please enter a number.".into(),
            "date" => "Please enter a valid date.".into(),
            "time" => "Please enter a valid time.".into(),
            _ => "Please enter a valid value.".into(),
        };
    }
    String::new()
}

// ---------------------------------------------------------------------------
// checkValidity / reportValidity algorithms
// ---------------------------------------------------------------------------

/// Control `checkValidity()`: candidate + unsatisfied → fire
/// cancelable non-bubbling `invalid`, return false.
pub(crate) fn check_validity_control(
    ctx: &mut Context,
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
) -> bool {
    if will_validate(node) && !compute_validity(ctx, node, state).valid() {
        dispatch_js_event(ctx, state, node, "invalid", false, true);
        return false;
    }
    true
}

/// Control `reportValidity()`: like check, plus focus when the
/// `invalid` event was not canceled.
pub(crate) fn report_validity_control(
    ctx: &mut Context,
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
) -> bool {
    if will_validate(node) && !compute_validity(ctx, node, state).valid() {
        let not_canceled = dispatch_js_event(ctx, state, node, "invalid", false, true);
        if not_canceled {
            focus_element(state, node, ctx);
        }
        return false;
    }
    true
}

/// The form's candidate controls that do not satisfy their
/// constraints, in tree order.
fn invalid_controls(
    ctx: &mut Context,
    form: &NodeRef,
    state: &Rc<RefCell<HostState>>,
) -> Vec<NodeRef> {
    form_controls(form)
        .into_iter()
        .filter(|c| will_validate(c) && !compute_validity(ctx, c, state).valid())
        .collect()
}

/// Form `checkValidity()` (statically validate): fire `invalid`
/// at every failing candidate, return whether all passed.
pub(crate) fn check_validity_form(
    ctx: &mut Context,
    form: &NodeRef,
    state: &Rc<RefCell<HostState>>,
) -> bool {
    // M252: a submit attempt counts as user interaction
    // for :user-valid/:user-invalid on every candidate.
    for control in form_controls(form) {
        veyra_dom::validity::mark_user_interacted(&control);
    }
    crate::bindings::bump_style_generation(state);
    let invalid = invalid_controls(ctx, form, state);
    for control in &invalid {
        dispatch_js_event(ctx, state, control, "invalid", false, true);
    }
    invalid.is_empty()
}

/// Interactively validate (form `reportValidity()` + the
/// submit path): fire `invalid` at every failing candidate,
/// focus the first whose event was not canceled, return
/// whether submission may proceed.
pub(crate) fn interactively_validate_form(
    ctx: &mut Context,
    form: &NodeRef,
    state: &Rc<RefCell<HostState>>,
) -> bool {
    // M252: a submit attempt counts as user interaction
    // for :user-valid/:user-invalid on every candidate.
    for control in form_controls(form) {
        veyra_dom::validity::mark_user_interacted(&control);
    }
    crate::bindings::bump_style_generation(state);
    let invalid = invalid_controls(ctx, form, state);
    let mut first_uncanceled: Option<NodeRef> = None;
    for control in &invalid {
        let not_canceled = dispatch_js_event(ctx, state, control, "invalid", false, true);
        if not_canceled && first_uncanceled.is_none() {
            first_uncanceled = Some(control.clone());
        }
    }
    if let Some(control) = first_uncanceled {
        focus_element(state, &control, ctx);
    }
    invalid.is_empty()
}

// ---------------------------------------------------------------------------
// JS surface
// ---------------------------------------------------------------------------

fn validity_proto(state: &Rc<RefCell<HostState>>, ctx: &mut Context) -> JsObject {
    if let Some(p) = get_from_refs(state, "__validity_state_proto", ctx).and_then(|v| v.as_object())
    {
        return p;
    }
    let p = ObjectInitializer::new(ctx).build();
    set_to_string_tag(&p, "ValidityState", ctx);
    store_in_refs(state, "__validity_state_proto", BoaValue::from(p.clone()), ctx);
    p
}

fn wrap_validity(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    v: &Validity,
) -> BoaValue {
    let proto = validity_proto(state, ctx);
    let obj = JsObject::from_proto_and_data(Some(proto), ());
    for (name, flag) in [
        ("valueMissing", v.value_missing),
        ("typeMismatch", v.type_mismatch),
        ("patternMismatch", v.pattern_mismatch),
        ("tooLong", v.too_long),
        ("tooShort", v.too_short),
        ("rangeUnderflow", v.range_underflow),
        ("rangeOverflow", v.range_overflow),
        ("stepMismatch", v.step_mismatch),
        ("badInput", v.bad_input),
        ("customError", v.custom_error),
        ("valid", v.valid()),
    ] {
        let _ = obj.set(JsString::from(name), js_bool(flag), false, ctx);
    }
    BoaValue::from(obj)
}

/// Install the constraint-validation members on one control
/// prototype (input/textarea/select/button/fieldset/output).
pub(crate) fn install_validation_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), crate::runtime::JsError> {
    let get = native_fn(ctx, "get willValidate", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        Ok(js_bool(will_validate(&node)))
    });
    define_accessor(proto, "willValidate", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get validity", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let v = compute_validity(ctx, &node, state);
        Ok(wrap_validity(ctx, state, &v))
    });
    define_accessor(proto, "validity", Some(get), None, ctx)?;

    let get = native_fn(
        ctx,
        "get validationMessage",
        0,
        state,
        |this, _args, state, ctx| {
            let node = this_node(this)?;
            Ok(js_str(&validation_message(ctx, &node, state)))
        },
    );
    define_accessor(proto, "validationMessage", Some(get), None, ctx)?;

    set_method(proto, ctx, state, "checkValidity", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        Ok(js_bool(check_validity_control(ctx, &node, state)))
    });
    set_method(proto, ctx, state, "reportValidity", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        Ok(js_bool(report_validity_control(ctx, &node, state)))
    });
    set_method(
        proto,
        ctx,
        state,
        "setCustomValidity",
        1,
        |this, args, state, ctx| {
            let node = this_node(this)?;
            let message = arg_string(args, 0, ctx)?;
            set_custom_message(&node, state, message);
            Ok(BoaValue::undefined())
        },
    );
    Ok(())
}

/// Boolean content-attribute reflection local to this module
/// (`noValidate` / `formNoValidate` — the idl_reflect helper
/// is private to that module).
fn install_bool_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    prop: &'static str,
    attribute: &'static str,
) -> Result<(), crate::runtime::JsError> {
    let get = native_fn(ctx, "get", 0, state, move |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        Ok(js_bool(has_attr(&node, attribute)))
    });
    let set = native_fn(ctx, "set", 1, state, move |this, args, state, _ctx| {
        let node = this_node(this)?;
        let on = args.first().map(|v| v.to_boolean()).unwrap_or(false);
        if on {
            node.borrow_mut().set_attribute(attribute, "");
        } else {
            node.borrow_mut().remove_attribute(attribute);
        }
        crate::bindings::bump_style_generation(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, prop, Some(get), Some(set), ctx)?;
    Ok(())
}

/// Form-level members: `checkValidity` / `reportValidity` /
/// `noValidate`. Called from `install_form_members`.
pub(crate) fn install_form_validation_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), crate::runtime::JsError> {
    set_method(proto, ctx, state, "checkValidity", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        Ok(js_bool(check_validity_form(ctx, &node, state)))
    });
    set_method(proto, ctx, state, "reportValidity", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        Ok(js_bool(interactively_validate_form(ctx, &node, state)))
    });
    install_bool_reflect(proto, ctx, state, "noValidate", "novalidate")
}

/// `formNoValidate` on submit-capable controls (input/button).
pub(crate) fn install_form_no_validate(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), crate::runtime::JsError> {
    install_bool_reflect(proto, ctx, state, "formNoValidate", "formnovalidate")
}

/// The `ValidityState` abstract constructor (illegal to call),
/// wired to the shared proto instances chain to.
pub(crate) fn validity_state_ctor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<boa_engine::object::builtins::JsFunction, crate::runtime::JsError> {
    let proto = validity_proto(state, ctx);
    crate::bindings::build_abstract_constructor(ctx, state, "ValidityState", &proto)
}


/// `HTMLFieldSetElement` basics beside validation (M237):
/// `disabled` reflection (drives the barred-descendants rule)
/// and `type` === "fieldset".
pub(crate) fn install_fieldset_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), crate::runtime::JsError> {
    install_bool_reflect(proto, ctx, state, "disabled", "disabled")?;
    let get = native_fn(ctx, "get type", 0, state, |_this, _args, _state, _ctx| {
        Ok(js_str("fieldset"))
    });
    define_accessor(proto, "type", Some(get), None, ctx)
}
