//! M252: form-control validity + sibling pseudo-class state
//! for selector matching (`:valid` / `:invalid` /
//! `:user-valid` / `:user-invalid` / `:required` /
//! `:optional` / `:read-only` / `:read-write` /
//! `:placeholder-shown` / `:default` / `:indeterminate`).
//!
//! The style engine has no JS and no live `InputState`
//! (that lives in veyra-js), so the JS layer pushes the
//! live fields it owns into a thread-local overlay keyed
//! by node pointer — the `reactions::DEFINED` pattern.
//! Everything derivable from the DOM itself (attributes,
//! tree shape, option selectedness defaults) is computed
//! here from the live tree, so a control script never
//! touched still matches correctly on first paint.
//! Overlay fields, all optional:
//! - `value` / `default_value`: script/user-edited value;
//!   absent = the `value` attribute (input) or text
//!   content (textarea).
//! - `checked` / `indeterminate`: absent = `checked` attr.
//! - `files_len`: absent = 0 (no selection before JS).
//! - `custom_error`: `setCustomValidity` non-empty.
//! - `pattern_mismatch`: computed by the JS layer with
//!   Boa's RegExp (no regex engine here); `None` = not
//!   yet computed, treated as matching (recorded: a
//!   pattern-only-invalid control matches `:valid` until
//!   script touches it or reads computed style, which
//!   refreshes the flag first).
//! - `select_missing`: select valueMissing from live
//!   selection state; `None` = derive from `selected`
//!   attributes / first-option default.
//! - `user_interacted`: typing, checking, or a submit
//!   attempt touched the control (`:user-valid` gate).
//!
//! The constraint bool mirrors veyra-js M237
//! `compute_validity` flag-for-flag (email/url grammar,
//! length dirty approximation, numeric/temporal range +
//! step); the JS `ValidityState` flags remain the flag
//! source, this module is the selector source, and the
//! M252 gate pins their agreement on the shared cases.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::node::{parent_node, text_content, NodeRef};
use crate::traversal::descendants_inclusive;

#[derive(Debug, Clone, Default)]
pub struct ControlState {
    pub value: Option<String>,
    pub default_value: Option<String>,
    pub checked: Option<bool>,
    pub indeterminate: bool,
    pub files_len: Option<usize>,
    pub custom_error: bool,
    pub pattern_mismatch: Option<bool>,
    pub select_missing: Option<bool>,
    pub user_interacted: bool,
}

thread_local! {
    static OVERLAY: RefCell<HashMap<usize, ControlState>> =
        RefCell::new(HashMap::new());
}

fn key(node: &NodeRef) -> usize {
    Rc::as_ptr(node) as usize
}

/// Merge live fields from the JS layer. `None` fields in
/// `patch` keep their previous overlay value, except
/// `pattern_mismatch`, which the caller resets explicitly
/// via [`set_pattern_mismatch`] when the value changes.
pub fn update_control(node: &NodeRef, patch: ControlState) {
    OVERLAY.with(|o| {
        let mut map = o.borrow_mut();
        let entry = map.entry(key(node)).or_default();
        if patch.value.is_some() {
            entry.value = patch.value;
        }
        if patch.default_value.is_some() {
            entry.default_value = patch.default_value;
        }
        if patch.checked.is_some() {
            entry.checked = patch.checked;
        }
        entry.indeterminate = patch.indeterminate;
        if patch.files_len.is_some() {
            entry.files_len = patch.files_len;
        }
        if patch.select_missing.is_some() {
            entry.select_missing = patch.select_missing;
        }
        entry.user_interacted |= patch.user_interacted;
    });
}

pub fn set_custom_error(node: &NodeRef, on: bool) {
    OVERLAY.with(|o| {
        o.borrow_mut().entry(key(node)).or_default().custom_error = on;
    });
}

pub fn set_pattern_mismatch(node: &NodeRef, mismatch: Option<bool>) {
    OVERLAY.with(|o| {
        o.borrow_mut()
            .entry(key(node))
            .or_default()
            .pattern_mismatch = mismatch;
    });
}

pub fn mark_user_interacted(node: &NodeRef) {
    OVERLAY.with(|o| {
        o.borrow_mut()
            .entry(key(node))
            .or_default()
            .user_interacted = true;
    });
}

fn overlay(node: &NodeRef) -> ControlState {
    OVERLAY.with(|o| o.borrow().get(&key(node)).cloned().unwrap_or_default())
}

// ---------------------------------------------------------------------------
// DOM-derived helpers
// ---------------------------------------------------------------------------

fn tag(node: &NodeRef) -> Option<String> {
    node.borrow().tag_name_lower()
}

fn attr(node: &NodeRef, name: &str) -> Option<String> {
    node.borrow().get_attribute(name).map(str::to_string)
}

fn has_attr(node: &NodeRef, name: &str) -> bool {
    node.borrow().get_attribute(name).is_some()
}

pub fn input_type(node: &NodeRef) -> String {
    let ty = attr(node, "type")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if ty.is_empty() {
        "text".to_string()
    } else {
        ty
    }
}

fn live_value(node: &NodeRef, ov: &ControlState) -> String {
    if let Some(v) = &ov.value {
        return v.clone();
    }
    match tag(node).as_deref() {
        Some("textarea") => text_content(node),
        _ => attr(node, "value").unwrap_or_default(),
    }
}

fn default_value(node: &NodeRef, ov: &ControlState) -> String {
    if let Some(v) = &ov.default_value {
        return v.clone();
    }
    match tag(node).as_deref() {
        Some("textarea") => text_content(node),
        _ => attr(node, "value").unwrap_or_default(),
    }
}

fn is_checked(node: &NodeRef) -> bool {
    overlay(node).checked.unwrap_or_else(|| has_attr(node, "checked"))
}

fn effectively_disabled(node: &NodeRef) -> bool {
    if has_attr(node, "disabled") {
        return true;
    }
    let mut cur = parent_node(node);
    while let Some(p) = cur {
        if tag(&p).as_deref() == Some("fieldset") && has_attr(&p, "disabled") {
            let first_legend = p
                .borrow()
                .children
                .iter()
                .find(|c| tag(c).as_deref() == Some("legend"))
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
        if tag(&p).as_deref() == Some("datalist") {
            return true;
        }
        cur = parent_node(&p);
    }
    false
}

const READONLY_TYPES: &[&str] = &[
    "text", "search", "url", "tel", "email", "password", "date", "month", "week", "time",
    "datetime-local", "number",
];
const TEXT_TYPES: &[&str] = &["text", "search", "url", "tel", "email", "password"];

/// Candidate for constraint validation (mirror of M237
/// `will_validate`).
pub fn will_validate(node: &NodeRef) -> bool {
    match tag(node).as_deref() {
        Some("input") => {
            let ty = input_type(node);
            if matches!(ty.as_str(), "hidden" | "reset" | "button") {
                return false;
            }
            if effectively_disabled(node) || has_datalist_ancestor(node) {
                return false;
            }
            !(has_attr(node, "readonly") && READONLY_TYPES.contains(&ty.as_str()))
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
// Constraint bool (mirror of M237 compute_validity().valid())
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

fn parse_month_index(raw: &str) -> Option<i64> {
    let mut it = raw.split('-');
    let y: i64 = it.next()?.parse().ok()?;
    let m: i64 = it.next()?.parse().ok()?;
    if it.next().is_some() || !(1..=12).contains(&m) || y < 1 {
        return None;
    }
    Some(y * 12 + (m - 1))
}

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
    // No URL parser in veyra-dom (veyra-core owns it and
    // depends on dom, not the reverse): scheme + non-empty
    // remainder is the honest subset; M237's JS check is
    // stricter and remains the ValidityState source.
    colon + 1 < value.len()
}

fn length_ok(node: &NodeRef, value: &str, default: &str) -> bool {
    if value == default {
        return true;
    }
    let len = value.encode_utf16().count();
    if let Some(max) = attr(node, "maxlength").and_then(|a| parse_non_negative_int(&a)) {
        if len > max {
            return false;
        }
    }
    if let Some(min) = attr(node, "minlength").and_then(|a| parse_non_negative_int(&a)) {
        if !value.is_empty() && len < min {
            return false;
        }
    }
    true
}

fn numeric_ok(node: &NodeRef, ty: &str, value: &str) -> bool {
    let is_number = matches!(ty, "number" | "range");
    let is_temporal = matches!(ty, "date" | "month" | "week" | "time" | "datetime-local");
    if !is_number && !is_temporal {
        return true;
    }
    if value.is_empty() {
        return true;
    }
    let scalar = if is_number {
        parse_finite(value)
    } else {
        temporal_scalar(ty, value)
    };
    let Some(scalar) = scalar else {
        return false; // badInput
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
    if min.is_some_and(|m| scalar < m) || max.is_some_and(|m| scalar > m) {
        return false;
    }
    let step_attr = attr(node, "step").unwrap_or_default();
    if step_attr.eq_ignore_ascii_case("any") || ty == "week" {
        return true;
    }
    let default_step = match ty {
        "time" | "datetime-local" => 60.0,
        _ => 1.0,
    };
    let step = parse_finite(&step_attr)
        .filter(|s| *s > 0.0)
        .unwrap_or(default_step);
    let base = min.unwrap_or(match ty {
        "month" => parse_month_index("1970-01").unwrap_or(0) as f64,
        _ => 0.0,
    });
    let steps = (scalar - base) / step;
    (steps - steps.round()).abs() <= 1e-9
}

fn tree_root(node: &NodeRef) -> NodeRef {
    let mut cur = node.clone();
    while let Some(p) = parent_node(&cur) {
        cur = p;
    }
    cur
}

fn owner_form(node: &NodeRef) -> Option<NodeRef> {
    if let Some(id) = attr(node, "form") {
        let root = tree_root(node);
        return descendants_inclusive(&root).into_iter().find(|n| {
            tag(n).as_deref() == Some("form") && attr(n, "id").as_deref() == Some(id.as_str())
        });
    }
    let mut cur = parent_node(node);
    while let Some(p) = cur {
        if tag(&p).as_deref() == Some("form") {
            return Some(p);
        }
        cur = parent_node(&p);
    }
    None
}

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
            tag(n).as_deref() == Some("input")
                && input_type(n) == "radio"
                && attr(n, "name").as_deref() == Some(name.as_str())
                && match (&owner, owner_form(n)) {
                    (Some(a), Some(b)) => Rc::ptr_eq(a, &b),
                    (None, None) => true,
                    _ => false,
                }
        })
        .collect()
}

fn options_of(select: &NodeRef) -> Vec<NodeRef> {
    descendants_inclusive(select)
        .into_iter()
        .filter(|n| tag(n).as_deref() == Some("option"))
        .collect()
}

fn option_value(option: &NodeRef) -> String {
    attr(option, "value").unwrap_or_else(|| text_content(option).trim().to_string())
}

fn select_value_missing(node: &NodeRef, ov: &ControlState) -> bool {
    if let Some(m) = ov.select_missing {
        return m;
    }
    if !has_attr(node, "required") {
        return false;
    }
    let options = options_of(node);
    let selected: Vec<usize> = options
        .iter()
        .enumerate()
        .filter(|(_, o)| has_attr(o, "selected"))
        .map(|(i, _)| i)
        .collect();
    if has_attr(node, "multiple") {
        return selected.is_empty();
    }
    // No explicit selection: the first option is selected
    // by default in a single-select.
    let first = if selected.is_empty() && !options.is_empty() {
        Some(0)
    } else {
        selected.first().copied()
    };
    match first {
        None => true,
        Some(i) => {
            i == 0
                && options
                    .first()
                    .is_some_and(|o| option_value(o).is_empty())
        }
    }
}

/// The constraint bool for one control (candidate or not;
/// callers gate on [`will_validate`] for the pseudos).
pub fn control_valid(node: &NodeRef) -> bool {
    let ov = overlay(node);
    if ov.custom_error {
        return false;
    }
    match tag(node).as_deref() {
        Some("input") => {
            let ty = input_type(node);
            let required = has_attr(node, "required");
            let value = live_value(node, &ov);
            let missing = match ty.as_str() {
                "checkbox" => required && !is_checked(node),
                "radio" => {
                    let group = radio_group(node);
                    group.iter().any(|n| has_attr(n, "required"))
                        && !group.iter().any(|n| is_checked(n))
                }
                "file" => required && ov.files_len.unwrap_or(0) == 0,
                "hidden" | "submit" | "image" | "reset" | "button" | "range" | "color" => false,
                _ => required && value.is_empty(),
            };
            if missing {
                return false;
            }
            if !value.is_empty() {
                match ty.as_str() {
                    "email" => {
                        let bad = if has_attr(node, "multiple") {
                            value.split(',').any(|p| !valid_email(p.trim()))
                        } else {
                            !valid_email(&value)
                        };
                        if bad {
                            return false;
                        }
                    }
                    "url" => {
                        if !valid_absolute_url(&value) {
                            return false;
                        }
                    }
                    _ => {}
                }
                if TEXT_TYPES.contains(&ty.as_str())
                    && ov.pattern_mismatch == Some(true)
                {
                    return false;
                }
            }
            if TEXT_TYPES.contains(&ty.as_str())
                && !length_ok(node, &value, &default_value(node, &ov))
            {
                return false;
            }
            numeric_ok(node, &ty, &value)
        }
        Some("textarea") => {
            let value = live_value(node, &ov);
            if has_attr(node, "required") && value.is_empty() {
                return false;
            }
            length_ok(node, &value, &default_value(node, &ov))
        }
        Some("select") => !select_value_missing(node, &ov),
        _ => true,
    }
}

// ---------------------------------------------------------------------------
// Pseudo-class answers
// ---------------------------------------------------------------------------

fn is_form_or_fieldset(node: &NodeRef) -> bool {
    matches!(tag(node).as_deref(), Some("form") | Some("fieldset"))
}

/// Descendant listed controls that are candidates.
fn candidate_descendants(node: &NodeRef) -> Vec<NodeRef> {
    descendants_inclusive(node)
        .into_iter()
        .filter(|n| !Rc::ptr_eq(n, node) && will_validate(n))
        .collect()
}

pub fn matches_valid(node: &NodeRef) -> bool {
    if is_form_or_fieldset(node) {
        return candidate_descendants(node)
            .iter()
            .all(|n| control_valid(n));
    }
    will_validate(node) && control_valid(node)
}

pub fn matches_invalid(node: &NodeRef) -> bool {
    if is_form_or_fieldset(node) {
        return candidate_descendants(node)
            .iter()
            .any(|n| !control_valid(n));
    }
    will_validate(node) && !control_valid(node)
}

pub fn matches_user_valid(node: &NodeRef) -> bool {
    if is_form_or_fieldset(node) {
        let cands = candidate_descendants(node);
        return cands.iter().all(|n| control_valid(n))
            && cands.iter().any(|n| overlay(n).user_interacted);
    }
    will_validate(node) && control_valid(node) && overlay(node).user_interacted
}

pub fn matches_user_invalid(node: &NodeRef) -> bool {
    if is_form_or_fieldset(node) {
        return candidate_descendants(node)
            .iter()
            .any(|n| !control_valid(n) && overlay(n).user_interacted);
    }
    will_validate(node) && !control_valid(node) && overlay(node).user_interacted
}

fn can_be_required(node: &NodeRef) -> bool {
    match tag(node).as_deref() {
        Some("input") => !matches!(
            input_type(node).as_str(),
            "hidden" | "submit" | "image" | "reset" | "button" | "range" | "color"
        ),
        Some("select") | Some("textarea") => true,
        _ => false,
    }
}

pub fn matches_required(node: &NodeRef) -> bool {
    can_be_required(node) && has_attr(node, "required")
}

pub fn matches_optional(node: &NodeRef) -> bool {
    can_be_required(node) && !has_attr(node, "required")
}

fn is_editable(node: &NodeRef) -> bool {
    if has_attr(node, "contenteditable")
        && attr(node, "contenteditable").as_deref() != Some("false")
    {
        return true;
    }
    match tag(node).as_deref() {
        Some("textarea") => !has_attr(node, "readonly") && !effectively_disabled(node),
        Some("input") => {
            READONLY_TYPES.contains(&input_type(node).as_str())
                && !has_attr(node, "readonly")
                && !effectively_disabled(node)
        }
        _ => false,
    }
}

pub fn matches_read_write(node: &NodeRef) -> bool {
    is_editable(node)
}

pub fn matches_read_only(node: &NodeRef) -> bool {
    // Spec: everything not editable matches :read-only,
    // including plain elements.
    node.borrow().is_element() && !is_editable(node)
}

pub fn matches_placeholder_shown(node: &NodeRef) -> bool {
    match tag(node).as_deref() {
        Some("input") | Some("textarea") => {
            has_attr(node, "placeholder") && live_value(node, &overlay(node)).is_empty()
        }
        _ => false,
    }
}

pub fn matches_default(node: &NodeRef) -> bool {
    match tag(node).as_deref() {
        Some("input") => match input_type(node).as_str() {
            "checkbox" | "radio" => has_attr(node, "checked"),
            "submit" | "image" => {
                // The form's default button: first submit
                // control in tree order owned by the form.
                match owner_form(node) {
                    Some(form) => descendants_inclusive(&form)
                        .into_iter()
                        .find(|n| {
                            (tag(n).as_deref() == Some("input")
                                && matches!(input_type(n).as_str(), "submit" | "image"))
                                || (tag(n).as_deref() == Some("button")
                                    && !matches!(
                                        attr(n, "type")
                                            .unwrap_or_default()
                                            .to_ascii_lowercase()
                                            .as_str(),
                                        "reset" | "button"
                                    ))
                        })
                        .is_some_and(|first| Rc::ptr_eq(&first, node)),
                    None => false,
                }
            }
            _ => false,
        },
        Some("button") => {
            let ty = attr(node, "type").unwrap_or_default().to_ascii_lowercase();
            !matches!(ty.as_str(), "reset" | "button")
                && owner_form(node).is_some_and(|form| {
                    descendants_inclusive(&form)
                        .into_iter()
                        .find(|n| {
                            (tag(n).as_deref() == Some("input")
                                && matches!(input_type(n).as_str(), "submit" | "image"))
                                || (tag(n).as_deref() == Some("button")
                                    && !matches!(
                                        attr(n, "type")
                                            .unwrap_or_default()
                                            .to_ascii_lowercase()
                                            .as_str(),
                                        "reset" | "button"
                                    ))
                        })
                        .is_some_and(|first| Rc::ptr_eq(&first, node))
                })
        }
        Some("option") => has_attr(node, "selected"),
        _ => false,
    }
}

pub fn matches_indeterminate(node: &NodeRef) -> bool {
    match tag(node).as_deref() {
        Some("input") => match input_type(node).as_str() {
            "checkbox" => overlay(node).indeterminate,
            "radio" => !radio_group(node).iter().any(|n| is_checked(n)),
            _ => false,
        },
        Some("progress") => !has_attr(node, "value"),
        _ => false,
    }
}

/// M264 `:checked` (HTML): checkbox/radio whose checkedness is
/// true (live overlay wins over the attribute), or an `option`
/// whose selectedness is true (attribute; live selection state
/// lives in the JS select overlay — recorded remainder).
pub fn matches_checked(node: &NodeRef) -> bool {
    match tag(node).as_deref() {
        Some("input") => {
            matches!(input_type(node).as_str(), "checkbox" | "radio") && is_checked(node)
        }
        Some("option") => has_attr(node, "selected"),
        _ => false,
    }
}

/// Elements that can be disabled (HTML §`:disabled`): button,
/// input, select, textarea, optgroup, option, fieldset.
fn can_be_disabled(node: &NodeRef) -> bool {
    matches!(
        tag(node).as_deref(),
        Some("button" | "input" | "select" | "textarea" | "optgroup" | "option" | "fieldset")
    )
}

/// M264 `:disabled`: can-be-disabled and actually disabled
/// (own attribute or disabled fieldset ancestor, first-legend
/// exception included via `effectively_disabled`). An `option`
/// is also disabled by a disabled `optgroup` ancestor.
pub fn matches_disabled(node: &NodeRef) -> bool {
    if !can_be_disabled(node) {
        return false;
    }
    if effectively_disabled(node) {
        return true;
    }
    if tag(node).as_deref() == Some("option") {
        let mut cur = parent_node(node);
        while let Some(p) = cur {
            if tag(&p).as_deref() == Some("optgroup") && has_attr(&p, "disabled") {
                return true;
            }
            cur = parent_node(&p);
        }
    }
    false
}

/// M264 `:enabled`: can-be-disabled and not disabled.
pub fn matches_enabled(node: &NodeRef) -> bool {
    can_be_disabled(node) && !matches_disabled(node)
}

/// Bitmask of every M252 pseudo answer, for the style
/// sharing key: two elements with the same key inputs but
/// different validity state must not share computed style
/// when the sheet observes these pseudos.
pub fn pseudo_signature(node: &NodeRef) -> u16 {
    let mut sig = 0u16;
    for (bit, on) in [
        matches_valid(node),
        matches_invalid(node),
        matches_user_valid(node),
        matches_user_invalid(node),
        matches_required(node),
        matches_optional(node),
        matches_read_only(node),
        matches_read_write(node),
        matches_placeholder_shown(node),
        matches_default(node),
        matches_indeterminate(node),
        // M264: live checked/disabled state (overlay + fieldset
        // ancestry) is not in the element's own attributes.
        matches_checked(node),
        matches_disabled(node),
        matches_enabled(node),
    ]
    .into_iter()
    .enumerate()
    {
        if on {
            sig |= 1 << bit;
        }
    }
    sig
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{append_child, Node};

    fn el(tag: &str, attrs: &[(&str, &str)]) -> NodeRef {
        let n = Node::element(tag);
        for (k, v) in attrs {
            n.borrow_mut().set_attribute(k, v);
        }
        n
    }

    #[test]
    fn required_empty_invalid_then_overlay_value_valid() {
        let input = el("input", &[("required", "")]);
        assert!(matches_invalid(&input));
        assert!(!matches_valid(&input));
        update_control(
            &input,
            ControlState {
                value: Some("x".into()),
                ..Default::default()
            },
        );
        assert!(matches_valid(&input));
    }

    #[test]
    fn form_aggregation_and_barred() {
        let form = el("form", &[]);
        let bad = el("input", &[("required", "")]);
        let barred = el("input", &[("required", ""), ("disabled", "")]);
        let _ = append_child(&form, bad.clone());
        let _ = append_child(&form, barred.clone());
        assert!(matches_invalid(&form));
        assert!(!matches_invalid(&barred));
        assert!(!matches_valid(&barred));
        update_control(
            &bad,
            ControlState {
                value: Some("y".into()),
                ..Default::default()
            },
        );
        assert!(matches_valid(&form));
    }

    #[test]
    fn siblings() {
        let input = el("input", &[("placeholder", "name"), ("required", "")]);
        assert!(matches_placeholder_shown(&input));
        assert!(matches_required(&input));
        assert!(matches_read_write(&input));
        let div = el("div", &[]);
        assert!(matches_read_only(&div));
        assert!(!matches_optional(&div));
    }
}
