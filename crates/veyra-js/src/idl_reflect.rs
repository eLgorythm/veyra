//! IDL reflection batch (M232, audit tier-1 #2): the
//! attribute-reflecting properties standard scripts touch
//! constantly, installed per prototype family:
//! - HTMLElement: hidden/tabIndex/lang/dir/contentEditable/
//!   inert + Element role/aria* (ARIA reflection is on
//!   Element in the spec; installed there so SVG works too)
//! - input: disabled/required/readOnly/min/max/step/pattern/
//!   name/placeholder + valueAsNumber/valueAsDate-lite
//! - select: selectedIndex/name/disabled/required/length
//! - option: text/index/defaultSelected/disabled
//! - button: type/form/disabled/name/value
//! - img: alt/width/height
//! - anchor: protocol/host/hostname/port/pathname/search/
//!   hash/origin (+ text)
//! - details: open; template: content
//! Reflection rules follow the HTML spec's common shapes:
//! boolean = attribute presence, string = attribute or "",
//! enumerated contentEditable/dir validate on set.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{Context, JsError as BoaError, JsObject, JsValue as BoaValue};
use veyra_dom::{NodeKind, NodeRef};

use crate::bindings::{
    arg_string, define_accessor, ensure_input_state, input_type_of, js_bool, js_str, mark_mutated,
    native_fn, resolve_url_input, set_input_state, this_node, wrap_node,
};
use crate::runtime::{HostState, JsError};

fn attr(node: &NodeRef, name: &str) -> Option<String> {
    node.borrow().get_attribute(name).map(|v| v.to_string())
}

fn set_attr(state: &Rc<RefCell<HostState>>, node: &NodeRef, name: &str, value: &str) {
    node.borrow_mut().set_attribute(name, value);
    mark_mutated(state);
}

fn remove_attr(state: &Rc<RefCell<HostState>>, node: &NodeRef, name: &str) {
    node.borrow_mut().remove_attribute(name);
    mark_mutated(state);
}

/// Boolean attribute reflection (`hidden`, `disabled`, …).
fn bool_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    prop: &'static str,
    attr_name: &'static str,
) -> Result<(), JsError> {
    let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        Ok(js_bool(attr(&node, attr_name).is_some()))
    });
    let set = native_fn(ctx, &format!("set {prop}"), 1, state, move |this, args, state, _ctx| {
        let node = this_node(this)?;
        if args.first().is_some_and(|v| v.to_boolean()) {
            set_attr(state, &node, attr_name, "");
        } else {
            remove_attr(state, &node, attr_name);
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, prop, Some(get), Some(set), ctx)
}

/// String attribute reflection (missing attribute → "").
fn string_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    prop: &'static str,
    attr_name: &'static str,
) -> Result<(), JsError> {
    let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        Ok(js_str(&attr(&node, attr_name).unwrap_or_default()))
    });
    let set = native_fn(ctx, &format!("set {prop}"), 1, state, move |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        set_attr(state, &node, attr_name, &value);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, prop, Some(get), Some(set), ctx)
}

/// Nullable string reflection (ARIA): missing → null;
/// setting null removes the attribute.
fn nullable_string_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    prop: &'static str,
    attr_name: &'static str,
) -> Result<(), JsError> {
    let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        match attr(&node, attr_name) {
            Some(v) => Ok(js_str(&v)),
            None => Ok(BoaValue::null()),
        }
    });
    let set = native_fn(ctx, &format!("set {prop}"), 1, state, move |this, args, state, ctx| {
        let node = this_node(this)?;
        match args.first() {
            Some(v) if v.is_null() || v.is_undefined() => remove_attr(state, &node, attr_name),
            _ => {
                let value = arg_string(args, 0, ctx)?;
                set_attr(state, &node, attr_name, &value);
            }
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, prop, Some(get), Some(set), ctx)
}

/// Unsigned-long reflection (`img.width`): parse or 0.
fn ulong_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    prop: &'static str,
    attr_name: &'static str,
) -> Result<(), JsError> {
    let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let v = attr(&node, attr_name)
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| *v >= 0.0)
            .unwrap_or(0.0);
        Ok(BoaValue::from(v.floor()))
    });
    let set = native_fn(ctx, &format!("set {prop}"), 1, state, move |this, args, state, ctx| {
        let node = this_node(this)?;
        let v = args
            .first()
            .map(|a| a.to_number(ctx))
            .transpose()?
            .unwrap_or(0.0);
        let v = if v.is_finite() && v > 0.0 { v.floor() as u64 } else { 0 };
        set_attr(state, &node, attr_name, &v.to_string());
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, prop, Some(get), Some(set), ctx)
}

/// Element-level ARIA reflection (spec: on Element).
pub(crate) fn install_element_aria(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    nullable_string_reflect(proto, ctx, state, "role", "role")?;
    for (prop, attr_name) in [
        ("ariaLabel", "aria-label"),
        ("ariaHidden", "aria-hidden"),
        ("ariaExpanded", "aria-expanded"),
        ("ariaControls", "aria-controls"),
        ("ariaDescribedBy", "aria-describedby"),
        ("ariaLabelledBy", "aria-labelledby"),
        ("ariaChecked", "aria-checked"),
        ("ariaSelected", "aria-selected"),
        ("ariaDisabled", "aria-disabled"),
        ("ariaPressed", "aria-pressed"),
        ("ariaCurrent", "aria-current"),
        ("ariaLive", "aria-live"),
        ("ariaAtomic", "aria-atomic"),
        ("ariaBusy", "aria-busy"),
        ("ariaInvalid", "aria-invalid"),
        ("ariaRequired", "aria-required"),
        ("ariaReadOnly", "aria-readonly"),
        ("ariaValueNow", "aria-valuenow"),
        ("ariaValueMin", "aria-valuemin"),
        ("ariaValueMax", "aria-valuemax"),
        ("ariaValueText", "aria-valuetext"),
        ("ariaOrientation", "aria-orientation"),
        ("ariaSort", "aria-sort"),
        ("ariaHaspopup", "aria-haspopup"),
        ("ariaOwns", "aria-owns"),
        ("ariaFlowTo", "aria-flowto"),
        ("ariaActiveDescendant", "aria-activedescendant"),
        ("ariaAutoComplete", "aria-autocomplete"),
        ("ariaMultiLine", "aria-multiline"),
        ("ariaMultiSelectable", "aria-multiselectable"),
        ("ariaPlaceholder", "aria-placeholder"),
        ("ariaPosInSet", "aria-posinset"),
        ("ariaSetSize", "aria-setsize"),
        ("ariaLevel", "aria-level"),
        ("ariaModal", "aria-modal"),
        ("ariaGrabbed", "aria-grabbed"),
        ("ariaDropeffect", "aria-dropeffect"),
        ("ariaRelevant", "aria-relevant"),
        ("ariaKeyShortcuts", "aria-keyshortcuts"),
        ("ariaRoleDescription", "aria-roledescription"),
        ("ariaColCount", "aria-colcount"),
        ("ariaColIndex", "aria-colindex"),
        ("ariaColSpan", "aria-colspan"),
        ("ariaRowCount", "aria-rowcount"),
        ("ariaRowIndex", "aria-rowindex"),
        ("ariaRowSpan", "aria-rowspan"),
    ] {
        nullable_string_reflect(proto, ctx, state, prop, attr_name)?;
    }
    Ok(())
}

/// HTMLElement globals: hidden/tabIndex/lang/dir/
/// contentEditable/inert (+ accessKey/draggable/spellcheck/
/// translate/autocapitalize/inputMode/enterKeyHint/nonce —
/// same reflection shapes, audit-adjacent).
pub(crate) fn install_html_element_globals(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    bool_reflect(proto, ctx, state, "hidden", "hidden")?;
    bool_reflect(proto, ctx, state, "inert", "inert")?;
    bool_reflect(proto, ctx, state, "draggable", "draggable")?;
    // draggable is enumerated in spec ("true"/"false"/
    // "auto"); boolean reflection is the tier-1 shape
    // scripts read (`el.draggable === true` after set).
    string_reflect(proto, ctx, state, "lang", "lang")?;
    string_reflect(proto, ctx, state, "accessKey", "accesskey")?;
    string_reflect(proto, ctx, state, "nonce", "nonce")?;
    string_reflect(proto, ctx, state, "autocapitalize", "autocapitalize")?;
    string_reflect(proto, ctx, state, "inputMode", "inputmode")?;
    string_reflect(proto, ctx, state, "enterKeyHint", "enterkeyhint")?;

    // dir: enumerated ("ltr"/"rtl"/"auto"), invalid → "".
    let get = native_fn(ctx, "get dir", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let v = attr(&node, "dir").unwrap_or_default().to_ascii_lowercase();
        Ok(js_str(match v.as_str() {
            "ltr" | "rtl" | "auto" => &v,
            _ => "",
        }))
    });
    let set = native_fn(ctx, "set dir", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        set_attr(state, &node, "dir", &value);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "dir", Some(get), Some(set), ctx)?;

    // contentEditable: enumerated; getter normalizes
    // ""/"true" → "true", "false" → "false",
    // "plaintext-only" stays, anything else (incl. absent)
    // → "inherit". Setter throws SyntaxError on invalid.
    let get = native_fn(ctx, "get contentEditable", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let v = attr(&node, "contenteditable").map(|v| v.to_ascii_lowercase());
        Ok(js_str(match v.as_deref() {
            Some("") | Some("true") => "true",
            Some("false") => "false",
            Some("plaintext-only") => "plaintext-only",
            _ => "inherit",
        }))
    });
    let set = native_fn(ctx, "set contentEditable", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?.to_ascii_lowercase();
        match value.as_str() {
            "true" | "false" | "plaintext-only" => {
                set_attr(state, &node, "contenteditable", &value)
            }
            "inherit" => remove_attr(state, &node, "contenteditable"),
            _ => {
                return Err(crate::bindings::throw_dom_exception(
                    ctx,
                    "SyntaxError",
                    "The value provided ('invalid') is not one of 'true', 'false', 'plaintext-only', or 'inherit'.",
                ));
            }
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "contentEditable", Some(get), Some(set), ctx)?;

    // spellcheck: enumerated boolean; absent → true
    // (spec default state for most elements).
    let get = native_fn(ctx, "get spellcheck", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let v = attr(&node, "spellcheck").map(|v| v.to_ascii_lowercase());
        Ok(js_bool(!matches!(v.as_deref(), Some("false"))))
    });
    let set = native_fn(ctx, "set spellcheck", 1, state, |this, args, state, _ctx| {
        let node = this_node(this)?;
        let value = args.first().is_some_and(|v| v.to_boolean());
        set_attr(state, &node, "spellcheck", if value { "true" } else { "false" });
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "spellcheck", Some(get), Some(set), ctx)?;

    // translate: enumerated boolean, absent → true.
    let get = native_fn(ctx, "get translate", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let v = attr(&node, "translate").map(|v| v.to_ascii_lowercase());
        Ok(js_bool(!matches!(v.as_deref(), Some("no"))))
    });
    let set = native_fn(ctx, "set translate", 1, state, |this, args, state, _ctx| {
        let node = this_node(this)?;
        let value = args.first().is_some_and(|v| v.to_boolean());
        set_attr(state, &node, "translate", if value { "yes" } else { "no" });
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "translate", Some(get), Some(set), ctx)?;

    // tabIndex: reflected long; default -1, except
    // naturally focusable elements default 0.
    let get = native_fn(ctx, "get tabIndex", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        if let Some(v) = attr(&node, "tabindex").and_then(|v| v.trim().parse::<i64>().ok()) {
            return Ok(BoaValue::from(v as f64));
        }
        let tag = node.borrow().tag_name_lower().unwrap_or_default();
        let focusable = match tag.as_str() {
            "a" | "area" => attr(&node, "href").is_some(),
            "button" | "select" | "textarea" | "summary" => true,
            "input" => input_type_of(&node) != "hidden",
            _ => attr(&node, "contenteditable")
                .map(|v| v.to_ascii_lowercase())
                .is_some_and(|v| v.is_empty() || v == "true" || v == "plaintext-only"),
        };
        Ok(BoaValue::from(if focusable { 0.0 } else { -1.0 }))
    });
    let set = native_fn(ctx, "set tabIndex", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let v = args
            .first()
            .map(|a| a.to_number(ctx))
            .transpose()?
            .unwrap_or(0.0);
        let v = if v.is_finite() { v.trunc() as i64 } else { 0 };
        set_attr(state, &node, "tabindex", &v.to_string());
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "tabIndex", Some(get), Some(set), ctx)?;
    Ok(())
}

/// Input batch (also textarea where the spec shares:
/// disabled/required/readOnly/name/placeholder).
pub(crate) fn install_input_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    bool_reflect(proto, ctx, state, "disabled", "disabled")?;
    bool_reflect(proto, ctx, state, "required", "required")?;
    bool_reflect(proto, ctx, state, "readOnly", "readonly")?;
    string_reflect(proto, ctx, state, "name", "name")?;
    string_reflect(proto, ctx, state, "placeholder", "placeholder")?;
    string_reflect(proto, ctx, state, "min", "min")?;
    string_reflect(proto, ctx, state, "max", "max")?;
    string_reflect(proto, ctx, state, "step", "step")?;
    string_reflect(proto, ctx, state, "pattern", "pattern")?;
    string_reflect(proto, ctx, state, "title", "title")?;
    install_popover_invoker_reflect(proto, ctx, state)?;

    // valueAsNumber: NaN for non-numeric/empty; setter
    // writes the value model (number/date types).
    let get = native_fn(ctx, "get valueAsNumber", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        let value = ensure_input_state(&node, state).value;
        let n = value.trim().parse::<f64>().unwrap_or(f64::NAN);
        Ok(BoaValue::from(n))
    });
    let set = native_fn(ctx, "set valueAsNumber", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let v = args
            .first()
            .map(|a| a.to_number(ctx))
            .transpose()?
            .unwrap_or(f64::NAN);
        let mut s = ensure_input_state(&node, state);
        s.value = if v.is_nan() {
            String::new()
        } else if v == v.trunc() && v.abs() < 1e15 {
            format!("{}", v as i64)
        } else {
            format!("{v}")
        };
        set_input_state(&node, state, s);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "valueAsNumber", Some(get), Some(set), ctx)?;
    Ok(())
}

/// Select: selectedIndex/name/disabled/required/length.
pub(crate) fn install_select_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    bool_reflect(proto, ctx, state, "disabled", "disabled")?;
    bool_reflect(proto, ctx, state, "required", "required")?;
    string_reflect(proto, ctx, state, "name", "name")?;

    let get = native_fn(ctx, "get selectedIndex", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        let selected = crate::form::ensure_select_state(&node, state);
        Ok(BoaValue::from(
            selected.first().map(|i| *i as f64).unwrap_or(-1.0),
        ))
    });
    let set = native_fn(ctx, "set selectedIndex", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let v = args
            .first()
            .map(|a| a.to_number(ctx))
            .transpose()?
            .unwrap_or(-1.0);
        let options = crate::form::options_of(&node);
        if v >= 0.0 && (v as usize) < options.len() {
            crate::form::set_select_state(&node, state, vec![v as usize]);
        } else {
            crate::form::set_select_state(&node, state, Vec::new());
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "selectedIndex", Some(get), Some(set), ctx)?;

    let get = native_fn(ctx, "get length", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        Ok(BoaValue::from(crate::form::options_of(&node).len() as f64))
    });
    define_accessor(proto, "length", Some(get), None, ctx)?;
    Ok(())
}

/// Option: text/index/defaultSelected/disabled.
pub(crate) fn install_option_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    bool_reflect(proto, ctx, state, "disabled", "disabled")?;
    bool_reflect(proto, ctx, state, "defaultSelected", "selected")?;

    let get = native_fn(ctx, "get text", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        Ok(js_str(&crate::form::option_label(&node)))
    });
    let set = native_fn(ctx, "set text", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        // M236: through the primitives for live-range hooks.
        let children = node.borrow().children.clone();
        for child in children {
            let _ = veyra_dom::remove_child(&node, &child);
        }
        let text = veyra_dom::Node::text(&value);
        let _ = veyra_dom::append_child(&node, text);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "text", Some(get), Some(set), ctx)?;

    let get = native_fn(ctx, "get index", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let index = crate::form::owner_select(&node).and_then(|select| {
            crate::form::options_of(&select)
                .iter()
                .position(|o| Rc::ptr_eq(o, &node))
        });
        Ok(BoaValue::from(index.map(|i| i as f64).unwrap_or(-1.0)))
    });
    define_accessor(proto, "index", Some(get), None, ctx)?;
    Ok(())
}

/// M262: popoverTargetAction reflection (enumerated,
/// missing/invalid -> "toggle"). popoverTargetElement is a
/// recorded remainder.
pub(crate) fn install_popover_invoker_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let get = native_fn(ctx, "get popoverTargetAction", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let v = attr(&node, "popovertargetaction").unwrap_or_default().to_ascii_lowercase();
        Ok(js_str(match v.as_str() {
            "show" | "hide" => &v,
            _ => "toggle",
        }))
    });
    let set = native_fn(ctx, "set popoverTargetAction", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        set_attr(state, &node, "popovertargetaction", &value);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "popoverTargetAction", Some(get), Some(set), ctx)
}

/// Button: type/form/disabled/name/value.
pub(crate) fn install_button_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    bool_reflect(proto, ctx, state, "disabled", "disabled")?;
    string_reflect(proto, ctx, state, "name", "name")?;
    string_reflect(proto, ctx, state, "value", "value")?;
    install_popover_invoker_reflect(proto, ctx, state)?;

    // type: enumerated, missing/invalid → "submit".
    let get = native_fn(ctx, "get type", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let v = attr(&node, "type").unwrap_or_default().to_ascii_lowercase();
        Ok(js_str(match v.as_str() {
            "submit" | "reset" | "button" => &v,
            _ => "submit",
        }))
    });
    let set = native_fn(ctx, "set type", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        set_attr(state, &node, "type", &value);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "type", Some(get), Some(set), ctx)?;
    install_form_owner(proto, ctx, state)
}

/// `form` owner accessor (button/input/select/textarea/
/// fieldset/output/object): the owner form or null.
pub(crate) fn install_form_owner(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let get = native_fn(ctx, "get form", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        match crate::form::owner_form(&node) {
            Some(form) => Ok(BoaValue::from(wrap_node(&form, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(proto, "form", Some(get), None, ctx)
}

/// Img: alt/width/height.
pub(crate) fn install_img_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    string_reflect(proto, ctx, state, "alt", "alt")?;
    ulong_reflect(proto, ctx, state, "width", "width")?;
    ulong_reflect(proto, ctx, state, "height", "height")?;
    Ok(())
}

/// Anchor URL parts (read-only decomposition of the
/// resolved href; setters rewrite the href attribute
/// component-wise for the common parts).
pub(crate) fn install_anchor_url_parts(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    for part in [
        "protocol", "host", "hostname", "port", "pathname", "search", "hash", "origin",
    ] {
        let get = native_fn(ctx, &format!("get {part}"), 0, state, move |this, _args, state, _ctx| {
            let node = this_node(this)?;
            let href = attr(&node, "href").unwrap_or_default();
            let Some(url) = resolve_url_input(&href, None, state) else {
                return Ok(js_str(""));
            };
            let value = match part {
                "protocol" => format!("{}:", url.scheme),
                "host" => match url.port {
                    Some(p) if Some(p) != url.default_port() => format!("{}:{}", url.host, p),
                    _ => url.host.clone(),
                },
                "hostname" => url.host.clone(),
                "port" => match url.port {
                    Some(p) if Some(p) != url.default_port() => p.to_string(),
                    _ => String::new(),
                },
                "pathname" => {
                    if url.path.is_empty() && !url.host.is_empty() {
                        "/".to_string()
                    } else {
                        url.path.clone()
                    }
                }
                "search" => url
                    .query
                    .as_ref()
                    .map(|q| format!("?{q}"))
                    .unwrap_or_default(),
                "hash" => url
                    .fragment
                    .as_ref()
                    .filter(|f| !f.is_empty())
                    .map(|f| format!("#{f}"))
                    .unwrap_or_default(),
                "origin" => {
                    if url.host.is_empty() {
                        "null".to_string()
                    } else {
                        url.serialize_origin()
                    }
                }
                _ => String::new(),
            };
            Ok(js_str(&value))
        });
        // M241: the setters rewrite the href attribute
        // component-wise (origin stays read-only per spec).
        let set = if part == "origin" {
            None
        } else {
            Some(native_fn(
                ctx,
                &format!("set {part}"),
                1,
                state,
                move |this, args, state, ctx| {
                    let node = this_node(this)?;
                    let value = arg_string(args, 0, ctx)?;
                    set_anchor_part(&node, state, part, &value);
                    Ok(BoaValue::undefined())
                },
            ))
        };
        define_accessor(proto, part, Some(get), set, ctx)?;
    }
    // text: the anchor's text content.
    let get = native_fn(ctx, "get text", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        Ok(js_str(&veyra_dom::text_content(&node)))
    });
    let set = native_fn(ctx, "set text", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        // M236: through the primitives for live-range hooks.
        let children = node.borrow().children.clone();
        for child in children {
            let _ = veyra_dom::remove_child(&node, &child);
        }
        let text = veyra_dom::Node::text(&value);
        let _ = veyra_dom::append_child(&node, text);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "text", Some(get), Some(set), ctx)?;
    // M241: download/hreflang/rel/target/type/ping string
    // reflection + referrerPolicy enumerated.
    string_reflect(proto, ctx, state, "download", "download")?;
    string_reflect(proto, ctx, state, "hreflang", "hreflang")?;
    string_reflect(proto, ctx, state, "rel", "rel")?;
    string_reflect(proto, ctx, state, "target", "target")?;
    string_reflect(proto, ctx, state, "type", "type")?;
    string_reflect(proto, ctx, state, "ping", "ping")?;
    // M248: a.relList (audit M246: undefined on anchor).
    token_list_accessor(proto, ctx, state, "relList", "rel")?;
    referrer_policy_reflect(proto, ctx, state)?;
    Ok(())
}

/// M241: rewrite one URL component of an anchor's href.
/// No href attribute → no-op (spec: url is null). Invalid
/// component values are ignored (the URL setters never
/// throw). The resolved URL is written back as the href
/// attribute, so `a.href` and the attribute stay in sync.
fn set_anchor_part(
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
    part: &str,
    value: &str,
) {
    let Some(href) = attr(node, "href") else {
        return;
    };
    let Some(mut url) = resolve_url_input(&href, None, state) else {
        return;
    };
    let value = value.trim();
    match part {
        "protocol" => {
            let scheme = value.strip_suffix(':').unwrap_or(value).to_ascii_lowercase();
            let valid = !scheme.is_empty()
                && scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
            if !valid {
                return;
            }
            url.scheme = scheme;
        }
        "host" | "hostname" => {
            if value.is_empty() {
                if matches!(url.scheme.as_str(), "http" | "https" | "ws" | "wss") {
                    return;
                }
                url.host = String::new();
                url.port = None;
            } else {
                if value.chars().any(|c| {
                    c.is_whitespace()
                        || matches!(c, '#' | '/' | '?' | '@' | '\\' | '^' | '|' | '<' | '>' | '"' | '`')
                }) {
                    return;
                }
                if part == "host" {
                    match value.rsplit_once(':') {
                        Some((host, port)) if !value.starts_with('[') || value.contains("]:") => {
                            match port.parse::<u16>() {
                                Ok(p) => {
                                    url.host = host.to_ascii_lowercase();
                                    url.port = Some(p);
                                }
                                Err(_) if port.is_empty() => {
                                    url.host = host.to_ascii_lowercase();
                                    url.port = None;
                                }
                                Err(_) => return,
                            }
                        }
                        _ => url.host = value.to_ascii_lowercase(),
                    }
                } else {
                    url.host = value
                        .trim_start_matches('[')
                        .trim_end_matches(']')
                        .to_ascii_lowercase();
                }
            }
        }
        "port" => {
            if value.is_empty() {
                url.port = None;
            } else {
                match value.parse::<u32>() {
                    Ok(p) if p <= 65535 => url.port = Some(p as u16),
                    _ => return,
                }
            }
        }
        "pathname" => {
            let mut path = value.replace(' ', "%20");
            if !url.host.is_empty() && !path.starts_with('/') {
                path = format!("/{path}");
            }
            url.path = path;
        }
        "search" => {
            let query = value.strip_prefix('?').unwrap_or(value);
            url.query = if query.is_empty() {
                None
            } else {
                Some(query.replace(' ', "%20"))
            };
        }
        "hash" => {
            let fragment = value.strip_prefix('#').unwrap_or(value);
            url.fragment = if fragment.is_empty() {
                None
            } else {
                Some(veyra_core::encode_fragment(fragment))
            };
        }
        _ => return,
    }
    let new_href = url.to_href();
    set_attr(state, node, "href", &new_href);
}

/// Details: open boolean reflection.
pub(crate) fn install_details_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    bool_reflect(proto, ctx, state, "open", "open")
}

/// Template: content — a DocumentFragment holding clones
/// of the template's children (cached per template;
/// mutations of the fragment do not write back into the
/// template — recorded remainder; the parser keeps
/// template children as light children, so moving them
/// would break innerHTML/serialization).
pub(crate) fn install_template_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let get = native_fn(ctx, "get content", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let key = format!("__template_content_{}", Rc::as_ptr(&node) as usize);
        if let Some(existing) =
            crate::bindings::get_from_refs(state, &key, ctx).and_then(|v| v.as_object())
        {
            return Ok(BoaValue::from(existing));
        }
        let fragment = veyra_dom::Node::document_fragment();
        for child in node.borrow().children.clone() {
            let clone = veyra_dom::clone_node(&child, true);
            let _ = veyra_dom::append_child(&fragment, clone);
        }
        let wrapped = wrap_node(&fragment, ctx, state);
        crate::bindings::store_in_refs(state, &key, BoaValue::from(wrapped.clone()), ctx);
        Ok(BoaValue::from(wrapped))
    });
    define_accessor(proto, "content", Some(get), None, ctx)
}

/// True when the node is an element (guard helper for
/// callers that install on shared protos).
#[allow(dead_code)]
pub(crate) fn is_element(node: &NodeRef) -> bool {
    matches!(node.borrow().kind, NodeKind::Element(_))
}

/// offset*/clientTop/Left (M232, audit #4): geometry from
/// the layout hook (which now flushes synchronously after
/// DOM mutation), border widths + position from the style
/// hook. offsetParent = nearest ancestor with
/// `position != static`, else `<body>`; null for
/// body/html/display:none. Values are rounded longs
/// (spec). No layout hook -> TypeError like
/// getBoundingClientRect.
pub(crate) fn install_offset_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    fn layout_rect(
        state: &Rc<RefCell<HostState>>,
        node: &NodeRef,
    ) -> Result<Option<(f32, f32, f32, f32)>, BoaError> {
        let hook = state.borrow().shared.borrow().layout_hook.clone();
        let Some(hook) = hook else {
            return Err(crate::bindings::type_error(
                "offset/client geometry requires a layout engine (no layout hook installed)",
            ));
        };
        Ok(hook(node))
    }
    fn border_width(state: &Rc<RefCell<HostState>>, node: &NodeRef, side: &str) -> f64 {
        let hook = state.borrow().shared.borrow().style_hook.clone();
        let Some(hook) = hook else { return 0.0 };
        let Some(style) = hook(node) else { return 0.0 };
        let name = format!("border-{side}-width");
        style
            .get_str(&name)
            .or_else(|| style.get_str("border-width"))
            .map(|v| v.to_css())
            .and_then(|css| {
                css.split_whitespace()
                    .next()
                    .and_then(|t| t.trim_end_matches("px").parse::<f64>().ok())
            })
            .unwrap_or(0.0)
    }
    fn position_of(state: &Rc<RefCell<HostState>>, node: &NodeRef) -> String {
        let hook = state.borrow().shared.borrow().style_hook.clone();
        let Some(hook) = hook else { return "static".into() };
        hook(node)
            .and_then(|s| s.get_str("position").map(|v| v.to_css()))
            .unwrap_or_else(|| "static".into())
    }
    fn offset_parent(state: &Rc<RefCell<HostState>>, node: &NodeRef) -> Option<NodeRef> {
        let tag = node.borrow().tag_name_lower().unwrap_or_default();
        if tag == "body" || tag == "html" {
            return None;
        }
        if layout_rect(state, node).ok().flatten().is_none() {
            return None;
        }
        let mut body = None;
        let mut current = veyra_dom::parent_node(node);
        while let Some(candidate) = current {
            if matches!(candidate.borrow().kind, NodeKind::Element(_)) {
                let ctag = candidate.borrow().tag_name_lower().unwrap_or_default();
                if ctag == "body" {
                    body = Some(candidate.clone());
                }
                if position_of(state, &candidate) != "static" {
                    return Some(candidate);
                }
            }
            current = veyra_dom::parent_node(&candidate);
        }
        body
    }

    for (name, pick) in [("offsetWidth", 2usize), ("offsetHeight", 3usize)] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, state, _ctx| {
            let node = this_node(this)?;
            let rect = layout_rect(state, &node)?.unwrap_or((0.0, 0.0, 0.0, 0.0));
            let v = if pick == 2 { rect.2 } else { rect.3 };
            Ok(BoaValue::from(v.round() as f64))
        });
        define_accessor(proto, name, Some(get), None, ctx)?;
    }
    for (name, horizontal) in [("offsetLeft", true), ("offsetTop", false)] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, state, _ctx| {
            let node = this_node(this)?;
            let Some(rect) = layout_rect(state, &node)? else {
                return Ok(BoaValue::from(0.0));
            };
            let (mut x, mut y) = (rect.0 as f64, rect.1 as f64);
            if let Some(parent) = offset_parent(state, &node) {
                if let Some(prect) = layout_rect(state, &parent)? {
                    x -= prect.0 as f64 + border_width(state, &parent, "left");
                    y -= prect.1 as f64 + border_width(state, &parent, "top");
                }
            }
            Ok(BoaValue::from(if horizontal { x } else { y }.round()))
        });
        define_accessor(proto, name, Some(get), None, ctx)?;
    }
    let get = native_fn(ctx, "get offsetParent", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        match offset_parent(state, &node) {
            Some(parent) => Ok(BoaValue::from(wrap_node(&parent, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(proto, "offsetParent", Some(get), None, ctx)?;
    for (name, side) in [("clientTop", "top"), ("clientLeft", "left")] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, state, _ctx| {
            let node = this_node(this)?;
            if layout_rect(state, &node)?.is_none() {
                return Ok(BoaValue::from(0.0));
            }
            Ok(BoaValue::from(border_width(state, &node, side).round()))
        });
        define_accessor(proto, name, Some(get), None, ctx)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// M241: sisa refleksi IDL (audit M240 tier-1 #1). Same shapes as
// M232: boolean = presence, string = attribute or "", enumerated
// validates on get (missing/invalid defaults per spec), long /
// unsigned-long parse with spec defaults. Setters always write
// the ATTRIBUTE (never an expando).
// ---------------------------------------------------------------------------

/// `long` reflection with a spec default (`maxLength` → -1).
/// Setter truncates; a negative value throws `IndexSizeError`
/// when `throw_negative` (the maxLength/minLength rule).
fn long_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    prop: &'static str,
    attr_name: &'static str,
    default: i64,
    throw_negative: bool,
) -> Result<(), JsError> {
    let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let v = attr(&node, attr_name)
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|v| *v >= 0)
            .unwrap_or(default);
        Ok(BoaValue::from(v as f64))
    });
    let set = native_fn(ctx, &format!("set {prop}"), 1, state, move |this, args, state, ctx| {
        let node = this_node(this)?;
        let v = args
            .first()
            .map(|a| a.to_number(ctx))
            .transpose()?
            .unwrap_or(0.0);
        if throw_negative && v < 0.0 {
            return Err(crate::bindings::throw_dom_exception(
                ctx,
                "IndexSizeError",
                &format!("The value provided ({v}) is negative."),
            ));
        }
        let v = if v.is_finite() { v.trunc() as i64 } else { 0 };
        set_attr(state, &node, attr_name, &v.to_string());
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, prop, Some(get), Some(set), ctx)
}

/// Unsigned-long reflection with a non-zero spec default
/// (`textarea.rows` → 2, `cols` → 20, `input.size` → 20,
/// `select.size` → 0).
fn ulong_default_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    prop: &'static str,
    attr_name: &'static str,
    default: u64,
) -> Result<(), JsError> {
    let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let v = attr(&node, attr_name)
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|v| *v > 0)
            .map(|v| v as u64)
            .unwrap_or(default);
        Ok(BoaValue::from(v as f64))
    });
    let set = native_fn(ctx, &format!("set {prop}"), 1, state, move |this, args, state, ctx| {
        let node = this_node(this)?;
        let v = args
            .first()
            .map(|a| a.to_number(ctx))
            .transpose()?
            .unwrap_or(0.0);
        let v = if v.is_finite() && v > 0.0 { v.trunc() as u64 } else { 0 };
        set_attr(state, &node, attr_name, &v.to_string());
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, prop, Some(get), Some(set), ctx)
}

/// Enumerated-attribute reflection: the getter lowercases and
/// validates against `keywords`; missing → `missing_default`,
/// invalid → `invalid_default` (the HTML enumerated rules).
/// The setter writes the raw value (the getter normalizes).
fn enumerated_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    prop: &'static str,
    attr_name: &'static str,
    keywords: &'static [&'static str],
    missing_default: &'static str,
    invalid_default: &'static str,
) -> Result<(), JsError> {
    let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let value = match attr(&node, attr_name) {
            None => missing_default,
            Some(raw) => {
                let lower = raw.to_ascii_lowercase();
                match keywords.iter().find(|k| **k == lower) {
                    Some(k) => k,
                    None => invalid_default,
                }
            }
        };
        Ok(js_str(value))
    });
    let set = native_fn(ctx, &format!("set {prop}"), 1, state, move |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        set_attr(state, &node, attr_name, &value);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, prop, Some(get), Some(set), ctx)
}

/// `referrerPolicy` reflection (img/anchor): enumerated over
/// the referrer-policy keywords, missing/invalid → "".
fn referrer_policy_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    enumerated_reflect(
        proto,
        ctx,
        state,
        "referrerPolicy",
        "referrerpolicy",
        &[
            "",
            "no-referrer",
            "no-referrer-when-downgrade",
            "same-origin",
            "origin",
            "strict-origin",
            "origin-when-cross-origin",
            "strict-origin-when-cross-origin",
            "unsafe-url",
        ],
        "",
        "",
    )
}

/// A live `DOMTokenList` accessor over `attr_name` (M241:
/// `form.relList` — the classList mechanism generalized).
pub(crate) fn token_list_accessor(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    prop: &'static str,
    attr_name: &'static str,
) -> Result<(), JsError> {
    let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _args, state, ctx| {
        let node = this_node(this)?;
        crate::class_list_bindings::element_token_list(state, &node, ctx, attr_name)
    });
    define_accessor(proto, prop, Some(get), None, ctx)
}

// --- date/time value math (valueAsDate / stepUp / stepDown) ---

/// Days since 1970-01-01 for a civil date (Hinnant's
/// algorithm); inverse in `civil_from_days`.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = ((m + 9) % 12) as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn parse_ymd(value: &str) -> Option<(i64, u32, u32)> {
    let mut parts = value.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Round-trip rejects overflow dates (2026-02-31).
    let days = days_from_civil(y, m, d);
    if civil_from_days(days) != (y, m, d) {
        return None;
    }
    Some((y, m, d))
}

fn parse_hms(value: &str) -> Option<i64> {
    // Milliseconds since midnight for HH:MM[:SS[.fff]].
    let mut parts = value.split(':');
    let h: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let (s, ms) = match parts.next() {
        None => (0, 0),
        Some(sec) => match sec.split_once('.') {
            Some((s, frac)) => {
                let mut f = frac.to_string();
                while f.len() < 3 {
                    f.push('0');
                }
                (s.parse().ok()?, f[..3].parse().ok()?)
            }
            None => (sec.parse().ok()?, 0),
        },
    };
    if parts.next().is_some() || !(0..24).contains(&h) || !(0..60).contains(&m) || !(0..60).contains(&s) {
        return None;
    }
    Some(((h * 60 + m) * 60 + s) * 1000 + ms)
}

/// The epoch-ms a date-family input value denotes (UTC), or
/// `None` for empty/invalid/non-date types. `datetime-local`
/// is read as UTC (recorded deviation: no local-TZ model in
/// the value layer; the string round-trips exactly).
fn date_value_ms(input_type: &str, value: &str) -> Option<i64> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    match input_type {
        "date" => {
            let (y, m, d) = parse_ymd(value)?;
            Some(days_from_civil(y, m, d) * 86_400_000)
        }
        "month" => {
            let (y, m) = value.split_once('-')?;
            let (y, m): (i64, u32) = (y.parse().ok()?, m.parse().ok()?);
            if !(1..=12).contains(&m) {
                return None;
            }
            Some(days_from_civil(y, m, 1) * 86_400_000)
        }
        "week" => {
            let (y, w) = value.split_once("-W")?;
            let (y, w): (i64, i64) = (y.parse().ok()?, w.parse().ok()?);
            if !(1..=53).contains(&w) {
                return None;
            }
            // ISO week 1 contains Jan 4; its Monday anchors.
            let jan4 = days_from_civil(y, 1, 4);
            let mon0 = (jan4 + 3).rem_euclid(7); // Thu epoch: Mon=0
            let monday = jan4 - mon0 + (w - 1) * 7;
            Some(monday * 86_400_000)
        }
        "time" => parse_hms(value),
        "datetime-local" => {
            let (date, time) = value.split_once(['T', ' '])?;
            let (y, m, d) = parse_ymd(date)?;
            Some(days_from_civil(y, m, d) * 86_400_000 + parse_hms(time)?)
        }
        _ => None,
    }
}

/// Format epoch-ms back into a date-family input value (UTC).
fn format_date_value(input_type: &str, ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let day_ms = ms.rem_euclid(86_400_000);
    let (y, m, d) = civil_from_days(days);
    let (hh, mm, ss) = (
        day_ms / 3_600_000,
        (day_ms / 60_000) % 60,
        (day_ms / 1000) % 60,
    );
    match input_type {
        "date" => format!("{y:04}-{m:02}-{d:02}"),
        "month" => format!("{y:04}-{m:02}"),
        "week" => {
            // ISO week: the Thursday of this week fixes the
            // week-year; week 1 contains that year's Jan 4.
            let mon0 = (days + 3).rem_euclid(7);
            let thursday = days - mon0 + 3;
            let (iso_y, _, _) = civil_from_days(thursday);
            let jan4 = days_from_civil(iso_y, 1, 4);
            let jan4_mon0 = (jan4 + 3).rem_euclid(7);
            let week1_monday = jan4 - jan4_mon0;
            let week = (days - mon0 - week1_monday) / 7 + 1;
            format!("{iso_y:04}-W{week:02}")
        }
        "time" => {
            if ss == 0 && day_ms % 1000 == 0 {
                format!("{hh:02}:{mm:02}")
            } else {
                format!("{hh:02}:{mm:02}:{ss:02}")
            }
        }
        "datetime-local" => format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}"),
        _ => String::new(),
    }
}

/// Trim float noise for stepped number values.
fn format_stepped(v: f64) -> String {
    let v = (v * 1e10).round() / 1e10;
    if v == v.trunc() && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// M241 input/textarea batch. `is_textarea` selects the
/// textarea-only rows (rows/cols/wrap/textLength); the shared
/// rows install on both prototypes.
pub(crate) fn install_input_m241(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    is_textarea: bool,
) -> Result<(), JsError> {
    long_reflect(proto, ctx, state, "maxLength", "maxlength", -1, true)?;
    long_reflect(proto, ctx, state, "minLength", "minlength", -1, true)?;
    string_reflect(proto, ctx, state, "autocomplete", "autocomplete")?;
    bool_reflect(proto, ctx, state, "autofocus", "autofocus")?;
    string_reflect(proto, ctx, state, "dirName", "dirname")?;

    // setRangeText (input text-family + textarea).
    crate::bindings::set_method(proto, ctx, state, "setRangeText", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let tag = node.borrow().tag_name_lower().unwrap_or_default();
        let applicable = tag == "textarea"
            || matches!(
                input_type_of(&node).as_str(),
                "text" | "search" | "tel" | "url" | "email" | "password"
            );
        if !applicable {
            return Err(crate::bindings::throw_dom_exception(
                ctx,
                "InvalidStateError",
                "setRangeText is not applicable to this input type.",
            ));
        }
        let replacement = arg_string(args, 0, ctx)?;
        let mut s = ensure_input_state(&node, state);
        let value = s.value.clone();
        let utf16_len = value.encode_utf16().count();
        let mut num = |i: usize, default: usize| -> usize {
            match args.get(i).and_then(|v| v.to_number(ctx).ok()) {
                Some(n) if n.is_finite() && n > 0.0 => (n.trunc() as usize).min(utf16_len),
                Some(n) if n.is_finite() => 0,
                _ => default,
            }
        };
        let sel_start16 = crate::bindings::char_to_utf16(&value, s.selection_start);
        let sel_end16 = crate::bindings::char_to_utf16(&value, s.selection_end);
        let start16 = num(1, sel_start16);
        let end16 = num(2, sel_end16).max(start16);
        let mode = match args.get(3) {
            Some(v) if !v.is_undefined() => v.to_string(ctx)?.to_std_string_lossy(),
            _ => "preserve".to_string(),
        };
        let start = crate::bindings::utf16_to_char(&value, start16);
        let end = crate::bindings::utf16_to_char(&value, end16);
        let chars: Vec<char> = value.chars().collect();
        let mut new_value: String = chars[..start].iter().collect();
        new_value.push_str(&replacement);
        new_value.extend(&chars[end..]);
        let repl_chars = replacement.chars().count();
        let (new_start, new_end) = match mode.as_str() {
            "select" => (start, start + repl_chars),
            "start" => (start, start),
            "end" => (start + repl_chars, start + repl_chars),
            _ => {
                // preserve: shift a selection after the range
                // by the length delta; clamp inside it.
                let delta = repl_chars as i64 - (end - start) as i64;
                let adj = |pos: usize| -> usize {
                    if pos <= start {
                        pos
                    } else if pos >= end {
                        (pos as i64 + delta).max(0) as usize
                    } else {
                        start + repl_chars
                    }
                };
                (adj(s.selection_start), adj(s.selection_end))
            }
        };
        s.value = new_value;
        s.selection_start = new_start;
        s.selection_end = new_end;
        s.anchor = new_start;
        set_input_state(&node, state, s);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });

    if is_textarea {
        ulong_default_reflect(proto, ctx, state, "rows", "rows", 2)?;
        ulong_default_reflect(proto, ctx, state, "cols", "cols", 20)?;
        enumerated_reflect(proto, ctx, state, "wrap", "wrap", &["soft", "hard"], "soft", "soft")?;
        let get = native_fn(ctx, "get textLength", 0, state, |this, _args, state, _ctx| {
            let node = this_node(this)?;
            let value = ensure_input_state(&node, state).value;
            Ok(BoaValue::from(value.encode_utf16().count() as f64))
        });
        define_accessor(proto, "textLength", Some(get), None, ctx)?;
        return Ok(());
    }

    ulong_default_reflect(proto, ctx, state, "size", "size", 20)?;
    string_reflect(proto, ctx, state, "accept", "accept")?;
    enumerated_reflect(
        proto,
        ctx,
        state,
        "capture",
        "capture",
        &["user", "environment"],
        "",
        "",
    )?;
    string_reflect(proto, ctx, state, "formTarget", "formtarget")?;
    enumerated_reflect(
        proto,
        ctx,
        state,
        "formMethod",
        "formmethod",
        &["get", "post", "dialog"],
        "get",
        "get",
    )?;
    enumerated_reflect(
        proto,
        ctx,
        state,
        "formEnctype",
        "formenctype",
        &[
            "application/x-www-form-urlencoded",
            "multipart/form-data",
            "text/plain",
        ],
        "application/x-www-form-urlencoded",
        "application/x-www-form-urlencoded",
    )?;
    bool_reflect(proto, ctx, state, "defaultChecked", "checked")?;

    // formAction: URL reflection; missing attribute reads the
    // document URL (spec missing-value default).
    let get = native_fn(ctx, "get formAction", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        match attr(&node, "formaction") {
            Some(raw) => Ok(js_str(
                &resolve_url_input(&raw, None, state)
                    .map(|u| u.to_href())
                    .unwrap_or(raw),
            )),
            None => Ok(js_str(
                &state
                    .borrow()
                    .shared
                    .borrow()
                    .document_url
                    .clone()
                    .unwrap_or_default(),
            )),
        }
    });
    let set = native_fn(ctx, "set formAction", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        set_attr(state, &node, "formaction", &value);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "formAction", Some(get), Some(set), ctx)?;

    // list: the <datalist> named by the `list` attribute in
    // the same tree, or null.
    let get = native_fn(ctx, "get list", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let Some(id) = attr(&node, "list").filter(|v| !v.is_empty()) else {
            return Ok(BoaValue::null());
        };
        let mut root = node.clone();
        while let Some(parent) = veyra_dom::parent_node(&root) {
            root = parent;
        }
        let found = veyra_dom::descendants_inclusive(&root).into_iter().find(|n| {
            n.borrow().tag_name_lower().as_deref() == Some("datalist")
                && n.borrow().get_attribute("id") == Some(id.as_str())
        });
        match found {
            Some(datalist) => Ok(BoaValue::from(wrap_node(&datalist, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(proto, "list", Some(get), None, ctx)?;

    // indeterminate: IDL-only state (never an attribute).
    let get = native_fn(ctx, "get indeterminate", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        Ok(js_bool(ensure_input_state(&node, state).indeterminate))
    });
    let set = native_fn(ctx, "set indeterminate", 1, state, |this, args, state, _ctx| {
        let node = this_node(this)?;
        let mut s = ensure_input_state(&node, state);
        s.indeterminate = args.first().is_some_and(|v| v.to_boolean());
        set_input_state(&node, state, s);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "indeterminate", Some(get), Some(set), ctx)?;

    // valueAsDate: Date at UTC for the date family; null for
    // other types / empty / invalid. Setter: null clears, a
    // Date writes the formatted value; other types ignore.
    let get = native_fn(ctx, "get valueAsDate", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let input_type = input_type_of(&node);
        let value = ensure_input_state(&node, state).value;
        match date_value_ms(&input_type, &value) {
            Some(ms) => {
                let global = ctx.global_object();
                let ctor = global
                    .get(boa_engine::JsString::from("Date"), ctx)?
                    .as_object()
                    .ok_or_else(|| crate::bindings::type_error("Date constructor missing"))?;
                let date = ctor.construct(&[BoaValue::from(ms as f64)], None, ctx)?;
                Ok(BoaValue::from(date))
            }
            None => Ok(BoaValue::null()),
        }
    });
    let set = native_fn(ctx, "set valueAsDate", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let input_type = input_type_of(&node);
        if !matches!(
            input_type.as_str(),
            "date" | "month" | "week" | "time" | "datetime-local"
        ) {
            return Ok(BoaValue::undefined());
        }
        let mut s = ensure_input_state(&node, state);
        match args.first() {
            Some(v) if v.is_null() || v.is_undefined() => s.value = String::new(),
            Some(v) => {
                let ms = match v.as_object() {
                    Some(obj) => obj
                        .get(boa_engine::JsString::from("getTime"), ctx)
                        .ok()
                        .and_then(|f| f.as_object())
                        .and_then(|f| {
                            boa_engine::object::builtins::JsFunction::from_object(f)
                                .and_then(|f| f.call(v, &[], ctx).ok())
                        })
                        .and_then(|n| n.as_number()),
                    None => None,
                };
                match ms {
                    Some(ms) if ms.is_finite() => {
                        s.value = format_date_value(&input_type, ms as i64)
                    }
                    _ => s.value = String::new(),
                }
            }
            None => s.value = String::new(),
        }
        set_input_state(&node, state, s);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "valueAsDate", Some(get), Some(set), ctx)?;

    // stepUp/stepDown: number/range arithmetic and the date
    // family (step in days/months/weeks/seconds per type),
    // clamped to min/max. Non-steppable types throw
    // InvalidStateError (spec).
    for (name, sign) in [("stepUp", 1.0f64), ("stepDown", -1.0f64)] {
        crate::bindings::set_method(proto, ctx, state, name, 0, move |this, args, state, ctx| {
            let node = this_node(this)?;
            let input_type = input_type_of(&node);
            let n = match args.first().and_then(|v| v.to_number(ctx).ok()) {
                Some(n) if n.is_finite() => n.trunc(),
                _ => 1.0,
            };
            let step_attr = attr(&node, "step")
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|v| *v > 0.0);
            let mut s = ensure_input_state(&node, state);
            match input_type.as_str() {
                "number" | "range" => {
                    let step = step_attr.unwrap_or(1.0);
                    let (min, max) = if input_type == "range" {
                        (
                            attr(&node, "min").and_then(|v| v.trim().parse().ok()).unwrap_or(0.0),
                            attr(&node, "max").and_then(|v| v.trim().parse().ok()).unwrap_or(100.0),
                        )
                    } else {
                        (
                            attr(&node, "min").and_then(|v| v.trim().parse().ok()).unwrap_or(f64::NEG_INFINITY),
                            attr(&node, "max").and_then(|v| v.trim().parse().ok()).unwrap_or(f64::INFINITY),
                        )
                    };
                    let current = s
                        .value
                        .trim()
                        .parse::<f64>()
                        .unwrap_or(if input_type == "range" {
                            (min + max) / 2.0
                        } else {
                            0.0
                        });
                    let next = (current + sign * n * step).clamp(min, max);
                    s.value = format_stepped(next);
                }
                "date" | "month" | "week" | "time" | "datetime-local" => {
                    let Some(current) = date_value_ms(&input_type, &s.value) else {
                        return Err(crate::bindings::throw_dom_exception(
                            ctx,
                            "InvalidStateError",
                            "stepUp/stepDown requires a valid value.",
                        ));
                    };
                    let default_step = if matches!(input_type.as_str(), "time" | "datetime-local") {
                        60.0
                    } else {
                        1.0
                    };
                    let step = step_attr.unwrap_or(default_step);
                    let next = if input_type == "month" {
                        let (y, m, _) = civil_from_days(current.div_euclid(86_400_000));
                        let total = y * 12 + (m as i64 - 1) + (sign * n * step) as i64;
                        days_from_civil(total.div_euclid(12), (total.rem_euclid(12) + 1) as u32, 1)
                            * 86_400_000
                    } else {
                        let unit_ms: i64 = match input_type.as_str() {
                            "date" => 86_400_000,
                            "week" => 7 * 86_400_000,
                            _ => 1000, // time / datetime-local: seconds
                        };
                        current + (sign * n * step * unit_ms as f64) as i64
                    };
                    let min = attr(&node, "min")
                        .and_then(|v| date_value_ms(&input_type, &v))
                        .unwrap_or(i64::MIN);
                    let max = attr(&node, "max")
                        .and_then(|v| date_value_ms(&input_type, &v))
                        .unwrap_or(i64::MAX);
                    s.value = format_date_value(&input_type, next.clamp(min, max));
                }
                _ => {
                    return Err(crate::bindings::throw_dom_exception(
                        ctx,
                        "InvalidStateError",
                        "stepUp/stepDown is not applicable to this input type.",
                    ));
                }
            }
            set_input_state(&node, state, s);
            mark_mutated(state);
            Ok(BoaValue::undefined())
        });
    }

    // showPicker: picker types exist but there is no picker
    // UI and no transient-activation model to satisfy —
    // NotAllowedError, the same answer Chrome gives without
    // user activation. Non-picker types: InvalidStateError.
    crate::bindings::set_method(proto, ctx, state, "showPicker", 0, |this, _args, _state, ctx| {
        let node = this_node(this)?;
        match input_type_of(&node).as_str() {
            "date" | "month" | "week" | "time" | "datetime-local" | "color" | "file" => {
                Err(crate::bindings::throw_dom_exception(
                    ctx,
                    "NotAllowedError",
                    "showPicker() requires transient user activation; no picker UI is available.",
                ))
            }
            _ => Err(crate::bindings::throw_dom_exception(
                ctx,
                "InvalidStateError",
                "showPicker() is not applicable to this input type.",
            )),
        }
    });
    Ok(())
}

/// M241 select batch: size/type/selectedOptions/add/item/
/// namedItem.
pub(crate) fn install_select_m241(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    ulong_default_reflect(proto, ctx, state, "size", "size", 0)?;
    let get = native_fn(ctx, "get type", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let multiple = attr(&node, "multiple").is_some();
        Ok(js_str(if multiple {
            "select-multiple"
        } else {
            "select-one"
        }))
    });
    define_accessor(proto, "type", Some(get), None, ctx)?;

    // selectedOptions: live-enough HTMLCollection snapshot per
    // access (selectedness re-read each time).
    let get = native_fn(ctx, "get selectedOptions", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let options = crate::form::options_of(&node);
        let selected = crate::form::ensure_select_state(&node, state);
        let nodes: Vec<NodeRef> = selected
            .iter()
            .filter_map(|i| options.get(*i).cloned())
            .collect();
        crate::collection_bindings::fresh_collection(
            state,
            &node,
            crate::collection_bindings::CollectionFilter::Static(nodes),
            crate::collection_bindings::CollectionKind::HtmlCollection,
            true,
            ctx,
        )
    });
    define_accessor(proto, "selectedOptions", Some(get), None, ctx)?;

    crate::bindings::set_method(proto, ctx, state, "item", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let n = args
            .first()
            .and_then(|v| v.to_number(ctx).ok())
            .unwrap_or(f64::NAN);
        if !n.is_finite() || n < 0.0 {
            return Ok(BoaValue::null());
        }
        match crate::form::options_of(&node).get(n.trunc() as usize) {
            Some(option) => Ok(BoaValue::from(wrap_node(option, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    crate::bindings::set_method(proto, ctx, state, "namedItem", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let name = arg_string(args, 0, ctx)?;
        let options = crate::form::options_of(&node);
        match crate::collection_bindings::named_item(&options, &name) {
            Some(option) => Ok(BoaValue::from(wrap_node(&option, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });

    // add(element[, before]): before is an option/optgroup in
    // this select or an index; absent/null appends.
    crate::bindings::set_method(proto, ctx, state, "add", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let Some(element) = args.first().and_then(|v| crate::bindings::arg_node(&[v.clone()], 0).ok())
        else {
            return Err(crate::bindings::type_error(
                "add() requires an option or optgroup element",
            ));
        };
        let tag = element.borrow().tag_name_lower().unwrap_or_default();
        if tag != "option" && tag != "optgroup" {
            return Err(crate::bindings::type_error(
                "add() requires an option or optgroup element",
            ));
        }
        // Resolve the reference node + its parent.
        let reference: Option<NodeRef> = match args.get(1) {
            None => None,
            Some(v) if v.is_null() || v.is_undefined() => None,
            Some(v) if v.as_number().is_some() => {
                let idx = v.as_number().unwrap();
                if idx < 0.0 {
                    None
                } else {
                    crate::form::options_of(&node).get(idx.trunc() as usize).cloned()
                }
            }
            Some(v) => crate::bindings::arg_node(&[v.clone()], 0).ok(),
        };
        let result = match &reference {
            Some(reference) => {
                let parent = veyra_dom::parent_node(reference).unwrap_or_else(|| node.clone());
                veyra_dom::insert_before(&parent, element.clone(), Some(reference))
            }
            None => veyra_dom::append_child(&node, element.clone()),
        };
        match result {
            Ok(()) => {
                mark_mutated(state);
                Ok(BoaValue::undefined())
            }
            Err(_) => Err(crate::bindings::throw_dom_exception(
                ctx,
                "HierarchyRequestError",
                "The element cannot be inserted at the specified point.",
            )),
        }
    });

    // M248: HTMLSelectElement.remove(index?) — overrides
    // ChildNode.remove on this proto (audit M246: the
    // ChildNode method ignored the index, so remove(0) was a
    // no-op on a detached select). Omitted index is a spec
    // no-op; out-of-range / negative likewise.
    crate::bindings::set_method(proto, ctx, state, "remove", 0, |this, args, state, ctx| {
        let node = this_node(this)?;
        let Some(arg) = args.first().filter(|v| !v.is_undefined()) else {
            return Ok(BoaValue::undefined());
        };
        let index = arg.to_number(ctx)?;
        if !index.is_finite() || index < 0.0 {
            return Ok(BoaValue::undefined());
        }
        let options = crate::form::options_of(&node);
        let removed_index = index.trunc() as usize;
        if let Some(option) = options.get(removed_index) {
            // Keep selectedness pointing at the same options:
            // indices above the removed one shift down, the
            // removed index drops out (gate caught value==""
            // after removing an unselected earlier option).
            let before = crate::form::ensure_select_state(&node, state);
            let removed_was_selected = before.contains(&removed_index);
            let mut after: Vec<usize> = before
                .into_iter()
                .filter(|i| *i != removed_index)
                .map(|i| if i > removed_index { i - 1 } else { i })
                .collect();
            if after.is_empty()
                && removed_was_selected
                && attr(&node, "multiple").is_none()
                && options.len() > 1
            {
                after.push(0);
            }
            crate::form::set_select_state(&node, state, after);
            if let Some(parent) = veyra_dom::parent_node(option) {
                let prev = veyra_dom::previous_sibling(option);
                let next = veyra_dom::next_sibling(option);
                if veyra_dom::remove_child(&parent, option).is_ok() {
                    mark_mutated(state);
                    crate::bindings::record_dom_mutation(
                        state,
                        ctx,
                        crate::observer::MutationEvent::ChildList {
                            target: parent,
                            added: Vec::new(),
                            removed: vec![option.clone()],
                            previous_sibling: prev,
                            next_sibling: next,
                        },
                    );
                }
            }
        }
        Ok(BoaValue::undefined())
    });
    Ok(())
}

/// M241 fieldset: elements (listed descendants) + name.
pub(crate) fn install_fieldset_m241(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    string_reflect(proto, ctx, state, "name", "name")?;
    let get = native_fn(ctx, "get elements", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        crate::collection_bindings::cached_collection(
            state,
            &node,
            crate::collection_bindings::CollectionFilter::FieldsetElements,
            crate::collection_bindings::CollectionKind::HtmlFormControlsCollection,
            true,
            "fieldset-elements",
            ctx,
        )
    });
    define_accessor(proto, "elements", Some(get), None, ctx)
}

/// M241 form: target/autocomplete/acceptCharset/rel/relList.
pub(crate) fn install_form_m241(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    string_reflect(proto, ctx, state, "target", "target")?;
    string_reflect(proto, ctx, state, "autocomplete", "autocomplete")?;
    string_reflect(proto, ctx, state, "acceptCharset", "accept-charset")?;
    string_reflect(proto, ctx, state, "rel", "rel")?;
    token_list_accessor(proto, ctx, state, "relList", "rel")
}

/// M241 table: border/cellPadding/cellSpacing (DOMString
/// reflection per spec).
pub(crate) fn install_table_m241(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    string_reflect(proto, ctx, state, "border", "border")?;
    string_reflect(proto, ctx, state, "cellPadding", "cellpadding")?;
    string_reflect(proto, ctx, state, "cellSpacing", "cellspacing")
}

/// M241 img: loading/decoding/crossOrigin/referrerPolicy/
/// useMap/isMap/fetchPriority + decode().
pub(crate) fn install_img_m241(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    enumerated_reflect(proto, ctx, state, "loading", "loading", &["eager", "lazy"], "eager", "eager")?;
    enumerated_reflect(
        proto,
        ctx,
        state,
        "decoding",
        "decoding",
        &["async", "sync", "auto"],
        "auto",
        "auto",
    )?;
    enumerated_reflect(
        proto,
        ctx,
        state,
        "fetchPriority",
        "fetchpriority",
        &["high", "low", "auto"],
        "auto",
        "auto",
    )?;
    referrer_policy_reflect(proto, ctx, state)?;
    string_reflect(proto, ctx, state, "useMap", "usemap")?;
    bool_reflect(proto, ctx, state, "isMap", "ismap")?;

    // crossOrigin: nullable enumerated — missing → null,
    // ""/"anonymous" → "anonymous", "use-credentials" stays,
    // anything else → "anonymous" (invalid-value default).
    let get = native_fn(ctx, "get crossOrigin", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        match attr(&node, "crossorigin") {
            None => Ok(BoaValue::null()),
            Some(raw) => Ok(js_str(
                if raw.eq_ignore_ascii_case("use-credentials") {
                    "use-credentials"
                } else {
                    "anonymous"
                },
            )),
        }
    });
    let set = native_fn(ctx, "set crossOrigin", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        match args.first() {
            Some(v) if v.is_null() || v.is_undefined() => remove_attr(state, &node, "crossorigin"),
            _ => {
                let value = arg_string(args, 0, ctx)?;
                set_attr(state, &node, "crossorigin", &value);
            }
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "crossOrigin", Some(get), Some(set), ctx)?;

    // decode(): resolves when the image is already decoded
    // (or has no source); rejects EncodingError when the load
    // failed or was never attempted (src set after load does
    // not fetch in this engine — honest, recorded).
    crate::bindings::set_method(proto, ctx, state, "decode", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let Some(url) = crate::bindings::img_src_url(&node, state) else {
            return crate::bindings::promise_resolve(ctx, BoaValue::undefined());
        };
        let hook = state.borrow().shared.borrow().image_hook.clone();
        match hook.and_then(|h| h(&url)) {
            Some(crate::runtime::ImageState::Loaded(_, _)) => {
                crate::bindings::promise_resolve(ctx, BoaValue::undefined())
            }
            Some(crate::runtime::ImageState::Failed) => crate::bindings::reject_dom_exception(
                ctx,
                "EncodingError",
                "The image could not be decoded.",
            ),
            None => crate::bindings::reject_dom_exception(
                ctx,
                "EncodingError",
                "The image has not been loaded.",
            ),
        }
    });
    Ok(())
}

#[cfg(test)]
mod m241_tests {
    use super::*;

    #[test]
    fn date_value_round_trips() {
        for (ty, value) in [
            ("date", "2026-12-25"),
            ("month", "2026-12"),
            ("week", "2026-W52"),
            ("week", "2027-W01"),
            ("time", "13:45"),
            ("time", "13:45:30"),
            ("datetime-local", "2026-12-25T13:45"),
        ] {
            let ms = date_value_ms(ty, value).unwrap();
            assert_eq!(format_date_value(ty, ms), value, "{ty} {value}");
        }
        assert_eq!(date_value_ms("date", "1970-01-01"), Some(0));
        assert_eq!(date_value_ms("date", "2026-02-31"), None);
        assert_eq!(date_value_ms("time", "24:00"), None);
        assert_eq!(date_value_ms("text", "2026-12-25"), None);
        // 2026-12-25 is a Friday in ISO week 52.
        let ms = date_value_ms("date", "2026-12-25").unwrap();
        assert_eq!(format_date_value("week", ms), "2026-W52");
    }

    #[test]
    fn stepped_format_trims_noise() {
        assert_eq!(format_stepped(0.30000000000000004), "0.3");
        assert_eq!(format_stepped(42.0), "42");
        assert_eq!(format_stepped(-1.5), "-1.5");
    }
}

/// M248: area rel/relList (audit M246 queue #1).
pub(crate) fn install_area_m248(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    string_reflect(proto, ctx, state, "rel", "rel")?;
    token_list_accessor(proto, ctx, state, "relList", "rel")
}
