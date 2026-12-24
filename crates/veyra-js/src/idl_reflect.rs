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

/// Button: type/form/disabled/name/value.
pub(crate) fn install_button_reflect(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    bool_reflect(proto, ctx, state, "disabled", "disabled")?;
    string_reflect(proto, ctx, state, "name", "name")?;
    string_reflect(proto, ctx, state, "value", "value")?;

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
        define_accessor(proto, part, Some(get), None, ctx)?;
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
    Ok(())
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
