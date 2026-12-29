//! `Element.style` (M95): a live `CSSStyleDeclaration`-like
//! object, one per element.
//!
//! Mechanism (LOCKED by the plan): a `JsProxy` with the same six
//! traps as the M49 storage proxy (`bindings.rs`, `build_storage_proxy`),
//! trap data = `HostState` + the element's `NodeRef`, and every
//! trap re-reads the element's `style` attribute (parse → operate
//! → write back), so the object is live even if the attribute is
//! set directly via `setAttribute`. No cross-tab leak: per-tab
//! runtimes, no statics (M41/M42 rule); the proxy is cached per
//! element in `__veyra_refs`, keyed by the node's address.
//!
//! The target carries the trap data plus the five methods and the
//! two accessors as its own properties (per element, closing over
//! the node — the shared proto cannot, it serves every element):
//! `getPropertyValue` / `setProperty` / `removeProperty` /
//! `getPropertyPriority` / `item` + `length` (getter only) +
//! `cssText` (getter + setter). That keeps method identity
//! (`el.style.getPropertyValue === el.style.getPropertyValue`)
//! and the correct strict-mode behaviour for `length` (a
//! getter-only accessor throws on assignment, like the real
//! thing). The target's own properties are all configurable, so
//! the traps may report them absent from `ownKeys` /
//! `getOwnPropertyDescriptor` without violating a proxy
//! invariant (the target stays extensible, no non-configurable
//! own properties — the M49 comment's rule).
//!
//! Property universe: `PropertyId::all_known()` (79 names) is
//! the single source of truth; camelCase names are generated
//! from `PropertyId::name()`, plus the `cssFloat` → `float`
//! alias (`float` is not a `PropertyId` — it is special-cased
//! here, never added to the engine's property table). Custom
//! properties (`--*`) work through the methods + `length` /
//! `item` / `cssText`, never through bracket access (Chrome
//! parity — they are not IDL attributes).
//!
//! The `has` trap is the React requirement (M89): it is true
//! exactly for (1) every `PropertyId` camelCase name, (2) every
//! property name present in the element's own inline
//! declarations (custom properties included), (3) the six
//! vendor-prefixed animation/transition names React's event
//! system probes (extracted from the real bundle — see
//! `REACT_VENDOR_PROPS`), (4) a canonical numeric index below
//! `length`, plus the target's own properties (the methods,
//! `length`, `cssText`). `get` of an unknown name returns
//! `undefined`.
//!
//! Value validation: a write parses `"{kebab}: {value}"` with
//! `parse_inline_style` (syntactic check — exactly one
//! declaration, property matches), then validates with
//! `expand_shorthand` + `validate_value` on every expanded
//! longhand (semantic check — this is what rejects
//! `color: notacolor` and `width: abc`, which the parser alone
//! keeps). An invalid value is a silent no-op, never a throw.
//! An empty-string write REMOVES the property (CSSOM). A write
//! that leaves the serialized attribute unchanged touches
//! nothing (no `mark_mutated`, no `MutationEvent`).
//!
//! Deliberate deviations from Chrome, recorded here (see the
//! eval §2 for the reasoning):
//! - `Object.keys(style)` returns only the numeric indices —
//!   not Chrome's full property-name list. The list-like surface
//!   (`length` / `item` / indexed access) is Tier 1; the
//!   enumeration of all 79 names is not.
//! - `delete style.color` removes the declaration (the storage
//!   parallel); Chrome's `delete` is a no-op (the property
//!   lives on the prototype there).
//! - `style.WebkitAnimation` (and the other vendor names) read
//!   `undefined` — they are `has`-only. Chrome returns `""`
//!   for them. React only does `in` checks, so this is safe.
//! - No shorthand expansion: `margin: 1px` stays a `margin`
//!   declaration, so `getPropertyValue("margin-top")` is `""`
//!   after setting `margin` (the plan's rule, not Chrome's).

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{
    Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue,
};
use boa_engine::object::{
    builtins::{JsArray, JsProxy},
    ObjectInitializer,
};
use boa_engine::property::PropertyKey;
use boa_gc::{custom_trace, Finalize, Trace};

use veyra_css::{parse_inline_style, CssStyleDeclaration, Declaration};
use veyra_dom::NodeRef;
use veyra_style::{expand_shorthand, validate_value, PropertyId};

use crate::bindings::{
    arg_string, define_accessor, define_data, get_from_refs, js_str, mark_mutated,
    native_fn, record_dom_mutation, set_method, store_in_refs, type_error,
};
use crate::observer::MutationEvent;
use crate::runtime::HostState;

/// The vendor-prefixed animation/transition names React 19.2.5's
/// event system probes — extracted from the real bundle
/// (`~/workspace/m89-logs/app.bundle.js`, 236,914 bytes):
/// `fr(e, t)` builds `{[e.toLowerCase()]: t.toLowerCase(),
/// ["Webkit"+e]: "webkit"+t, ["Moz"+e]: "moz"+t}` and `hr(e)`
/// checks `t in mr` (the style object) for each key of
/// `dr[event]`. The six keys across `animationend` /
/// `transitionend` are exactly these. Note the follow-on line
/// deletes the unprefixed keys when `AnimationEvent` is absent
/// from `window` (it is absent in Veyra), so the probes that
/// actually execute here are the `Webkit*` / `Moz*` variants —
/// but all six answer `true` from `has`, so either path works.
const REACT_VENDOR_PROPS: [&str; 6] = [
    "animation",
    "WebkitAnimation",
    "MozAnimation",
    "transition",
    "WebkitTransition",
    "MozTransition",
];

/// Trap data for one style proxy: the shared `HostState` + the
/// element. The empty `Trace` is sound on the same justification
/// as `StorageTrapData` (`bindings.rs`): `HostState` holds no
/// GC-managed pointer that is not reachable from the realm's own
/// roots, the `NodeRef` is plain Rust data (an `Rc`, not a Boa
/// value), and the data lives exactly as long as its realm.
pub(crate) struct StyleTrapData {
    pub state: Rc<RefCell<HostState>>,
    pub node: NodeRef,
}

unsafe impl Trace for StyleTrapData {
    custom_trace!(this, _mark, {});
}

impl Finalize for StyleTrapData {}

impl boa_engine::JsData for StyleTrapData {}

// ---------------------------------------------------------------------------
// Declaration helpers (pure Rust over the `style` attribute)
// ---------------------------------------------------------------------------

/// The element's current inline declarations (empty when the
/// attribute is absent or blank).
fn read_decls(node: &NodeRef) -> CssStyleDeclaration {
    match node.borrow().get_attribute("style") {
        Some(attr) if !attr.trim().is_empty() => parse_inline_style(attr),
        _ => CssStyleDeclaration::default(),
    }
}

/// Write `decls` back to the `style` attribute: `set_attribute`
/// + `mark_mutated` + an Attributes `MutationEvent` (same shape
/// as `setAttribute`'s record, name `"style"`). A write that
/// leaves the serialized attribute unchanged touches nothing.
fn write_decls(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
    decls: &CssStyleDeclaration,
) {
    let new_css = decls.to_css();
    let old = node.borrow().get_attribute("style").map(|v| v.to_string());
    if old.as_deref() == Some(new_css.as_str()) {
        return;
    }
    node.borrow_mut().set_attribute("style", &new_css);
    // M202: CSSOM provenance — CSP style-src-attr does not
    // block CSSOM writes (Chrome parity).
    node.borrow_mut().style_from_cssom = true;
    mark_mutated(state);
    record_dom_mutation(
        state,
        ctx,
        MutationEvent::Attributes {
            target: node.clone(),
            name: "style".to_string(),
            old_value: old,
        },
    );
}

/// kebab-case → camelCase (`background-color` →
/// `backgroundColor`). Custom names pass through unchanged.
/// Test-only: production code resolves names with
/// `camel_to_kebab` directly (the `known_camel_names`
/// unit test).
#[cfg(test)]
fn kebab_to_camel(kebab: &str) -> String {
    let mut out = String::with_capacity(kebab.len());
    let mut upper_next = false;
    for c in kebab.chars() {
        if c == '-' {
            upper_next = true;
        } else if upper_next {
            out.extend(c.to_uppercase());
            upper_next = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// camelCase → kebab-case (`backgroundColor` →
/// `background-color`). `cssFloat` is the `float` alias;
/// a leading capital produces a leading `-` (`WebkitAnimation`
/// → `-webkit-animation` — an unknown property, by design).
fn camel_to_kebab(camel: &str) -> String {
    if camel == "cssFloat" {
        return "float".to_string();
    }
    let mut out = String::with_capacity(camel.len() + 4);
    for c in camel.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// The kebab-case property name a JS property key resolves to,
/// or `None` when the key is not a known property. Custom
/// properties (`--*`) resolve to `None` here — they are
/// methods-only, never bracket-accessible. Order matters: the
/// lowercased key is tried first (so `"COLOR"` and
/// `"background-color"` work — CSS names are ASCII
/// case-insensitive), then the camelCase conversion (so
/// `"backgroundColor"` works).
pub(crate) fn kebab_for_key(key: &str) -> Option<String> {
    if key.starts_with("--") {
        return None;
    }
    let lower = key.to_ascii_lowercase();
    if lower == "float" {
        return Some(lower);
    }
    if !matches!(PropertyId::from_name(&lower), PropertyId::Unknown(_)) {
        return Some(lower);
    }
    let kebab = camel_to_kebab(key);
    if kebab == "float" {
        return Some(kebab);
    }
    if !matches!(PropertyId::from_name(&kebab), PropertyId::Unknown(_)) {
        return Some(kebab);
    }
    None
}

/// A trap key as its canonical string form. Boa's
/// `to_property_key` turns canonical numeric strings into
/// `PropertyKey::Index` (`"1"` → `Index(1)`), so a trap that
/// only matches `PropertyKey::String` NEVER sees an index key
/// — `style[1]` fell through to the target and read
/// `undefined` (caught by the js-eval smoke, M95; `item(1)`
/// worked throughout, which is what localized it).
/// Symbols have no string form and return `None`.
pub(crate) fn trap_key_string(pkey: &PropertyKey) -> Option<String> {
    match pkey {
        PropertyKey::String(name) => Some(name.to_std_string_lossy()),
        PropertyKey::Index(idx) => Some(idx.get().to_string()),
        PropertyKey::Symbol(_) => None,
    }
}

/// A string key is a canonical array index (`"0"`, `"12"` —
/// not `"01"`, `"-1"`, `"1.5"`, `""`) when it round-trips
/// through `usize`.
pub(crate) fn canonical_index(key: &str) -> Option<usize> {
    if key.is_empty() {
        return None;
    }
    let n: usize = key.parse().ok()?;
    if n.to_string() == key {
        Some(n)
    } else {
        None
    }
}

/// Parse `"{kebab}: {value}"` as one declaration. Returns
/// `None` unless the parse yields exactly that declaration
/// (a value containing a top-level `;` parses into two
/// declarations and is rejected — a `;` is not valid inside
/// a declaration value).
pub(crate) fn parse_single_declaration(kebab: &str, value: &str) -> Option<Declaration> {
    let decls = parse_inline_style(&format!("{kebab}: {value}"));
    if decls.declarations.len() != 1 {
        return None;
    }
    let decl = decls.declarations.into_iter().next().unwrap();
    if !decl.property.eq_ignore_ascii_case(kebab) {
        return None;
    }
    Some(decl)
}

/// A parsed declaration is valid when every longhand it
/// expands to validates (`expand_shorthand` returns an empty
/// vec for an unparseable shorthand — that is invalid, not
/// vacuously valid). `float` is not a `PropertyId`, so it is
/// checked here against its keyword set (+ the CSS-wide
/// keywords, which `validate_value` admits for every
/// property).
pub(crate) fn declaration_valid(decl: &Declaration) -> bool {
    if decl.property.starts_with("--") {
        return true;
    }
    if decl.property.eq_ignore_ascii_case("float") {
        return match &decl.value {
            veyra_css::CssValue::Keyword(k) => {
                matches!(
                    k.as_str(),
                    "left" | "right" | "none" | "inline-start" | "inline-end"
                )
            }
            veyra_css::CssValue::Var(_)
            | veyra_css::CssValue::Initial
            | veyra_css::CssValue::Inherit
            | veyra_css::CssValue::Unset => true,
            _ => false,
        };
    }
    let expanded = expand_shorthand(decl);
    !expanded.is_empty()
        && expanded
            .iter()
            .all(|d| validate_value(&PropertyId::from_name(&d.property), &d.value))
}

/// Replace the LAST declaration of `property` (case-insensitive,
/// like `CssStyleDeclaration::set`) with `new_decl`, or push it.
/// The parsed `Declaration` is kept whole, so `raw_value` keeps
/// the author's spelling.
pub(crate) fn apply_declaration(decls: &mut CssStyleDeclaration, new_decl: Declaration) {
    // M239: custom properties are case-sensitive (--X != --x).
    let same = |d: &Declaration| {
        if new_decl.property.starts_with("--") {
            d.property == new_decl.property
        } else {
            d.property.eq_ignore_ascii_case(&new_decl.property)
        }
    };
    if let Some(slot) = decls.declarations.iter().rposition(same)
    {
        decls.declarations[slot] = new_decl;
    } else {
        decls.declarations.push(new_decl);
    }
}

/// Set one property from a raw value string: empty value
/// REMOVES the property (CSSOM); otherwise parse + validate,
/// silently ignoring an invalid value. `priority_important`
/// forces the `!important` flag (the explicit `setProperty`
/// priority argument); a `!important` inside the value string
/// itself survives parsing and is kept.
fn set_one(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
    kebab: &str,
    value: &str,
    priority_important: bool,
) {
    let mut decls = read_decls(node);
    if value.is_empty() {
        if decls.remove(kebab) {
            write_decls(state, node, ctx, &decls);
        }
        return;
    }
    let Some(mut parsed) = parse_single_declaration(kebab, value) else {
        return;
    };
    if !declaration_valid(&parsed) {
        return;
    }
    if priority_important {
        parsed.important = true;
    }
    apply_declaration(&mut decls, parsed);
    write_decls(state, node, ctx, &decls);
}

/// M258: write one inline property from the WAAPI
/// `commitStyles()` path (same parse/validate/write shape
/// as `style.setProperty`).
pub(crate) fn set_inline_property(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
    kebab: &str,
    value: &str,
) {
    set_one(state, node, ctx, kebab, value, false);
}

// ---------------------------------------------------------------------------
// The proxy
// ---------------------------------------------------------------------------

/// `Element.style` for one element: the cached proxy from
/// `__veyra_refs` (keyed by the node's address — the cache
/// holds the proxy, the proxy holds the node, so the address
/// cannot be reused while the entry lives), or a fresh one.
pub(crate) fn element_style(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let key = format!("__style_{:p}", Rc::as_ptr(node));
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        return Ok(BoaValue::from(obj));
    }
    let proxy = build_style_proxy(state, node, ctx)?;
    store_in_refs(state, &key, BoaValue::from(proxy.clone()), ctx);
    Ok(BoaValue::from(proxy))
}

/// Build one style proxy: the shared (empty) proto from
/// `__veyra_refs`, a target carrying the trap data + the five
/// methods and two accessors as own properties (each closing
/// over this element's node), and the six traps.
fn build_style_proxy(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__element_style_proto", ctx)
        .and_then(|v| v.as_object())
    {
        Some(p) => p,
        None => {
            let p = ObjectInitializer::new(ctx).build();
            crate::bindings::set_to_string_tag(&p, "CSSStyleDeclaration", ctx);
            store_in_refs(state, "__element_style_proto", BoaValue::from(p.clone()), ctx);
            p
        }
    };
    let target = ObjectInitializer::with_native_data_and_proto(
        StyleTrapData {
            state: state.clone(),
            node: node.clone(),
        },
        proto,
        ctx,
    )
    .build();
    install_style_members(&target, ctx, state, node)?;
    let proxy = JsProxy::builder(target)
        .get(style_trap_get)
        .set(style_trap_set)
        .delete_property(style_trap_delete)
        .own_keys(style_trap_own_keys)
        .get_own_property_descriptor(style_trap_get_own_property_descriptor)
        .has(style_trap_has)
        .build(ctx)?;
    Ok(JsObject::from(proxy))
}

/// The five methods + two accessors on the target, each closing
/// over this element's node (the shared proto cannot — it
/// serves every element). The closures capture a plain-Rust
/// `NodeRef` (`Rc`, not a Boa value), so the `NativeFunction`
/// safety justification is the same as `make_native`'s: nothing
/// the GC could collect is captured, and the node is kept alive
/// by the `Rc` itself for exactly as long as the target lives.
fn install_style_members(
    target: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
) -> Result<(), BoaError> {
    // `length` — getter only (a getter-only accessor throws on
    // assignment in strict mode, like the real thing).
    let node_len = node.clone();
    let get = native_fn(ctx, "get length", 0, state, move |_this, _args, _state, _ctx| {
        Ok(BoaValue::from(read_decls(&node_len).declarations.len() as f64))
    });
    define_accessor(target, "length", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;

    // `cssText` — getter serializes, setter parses + replaces.
    let node_css = node.clone();
    let get = native_fn(ctx, "get cssText", 0, state, move |_this, _args, _state, _ctx| {
        Ok(js_str(&read_decls(&node_css).to_css()))
    });
    let node_css_set = node.clone();
    let set = native_fn(
        ctx,
        "set cssText",
        1,
        state,
        move |_this, args, state, ctx| {
            let value = arg_string(args, 0, ctx)?;
            // Chrome drops invalid declarations from a cssText
            // assignment (same semantic rule as `setProperty` —
            // `parse_inline_style` alone only rejects syntax
            // errors, M95 §0.7). The valid declarations replace
            // the whole declaration block.
            let mut decls = parse_inline_style(&value);
            decls
                .declarations
                .retain(|d| declaration_valid(d));
            write_decls(state, &node_css_set, ctx, &decls);
            Ok(BoaValue::undefined())
        },
    );
    define_accessor(target, "cssText", Some(get), Some(set), ctx)
        .map_err(|e| type_error(e.to_string()))?;

    let node_gpv = node.clone();
    set_method(
        target,
        ctx,
        state,
        "getPropertyValue",
        1,
        move |_this, args, _state, _ctx| {
            let raw = arg_string(args, 0, _ctx)?;
            // M239: custom property names are case-sensitive.
            let name = if raw.starts_with("--") { raw } else { raw.to_ascii_lowercase() };
            let decls = read_decls(&node_gpv);
            match decls.get(&name) {
                Some(d) => Ok(js_str(&d.raw_value)),
                None => Ok(js_str("")),
            }
        },
    );
    let node_sp = node.clone();
    set_method(
        target,
        ctx,
        state,
        "setProperty",
        3,
        move |_this, args, state, ctx| {
            let raw = arg_string(args, 0, ctx)?;
            let name = if raw.starts_with("--") { raw } else { raw.to_ascii_lowercase() };
            let value = arg_string(args, 1, ctx)?;
            let priority = arg_string(args, 2, ctx)?;
            if name.starts_with("--") {
                // Custom properties accept any parsed value.
                set_one(state, &node_sp, ctx, &name, &value, priority.eq_ignore_ascii_case("important"));
                return Ok(BoaValue::undefined());
            }
            if kebab_for_key(&name).is_none() {
                return Ok(BoaValue::undefined());
            }
            set_one(state, &node_sp, ctx, &name, &value, priority.eq_ignore_ascii_case("important"));
            Ok(BoaValue::undefined())
        },
    );
    let node_rp = node.clone();
    set_method(
        target,
        ctx,
        state,
        "removeProperty",
        1,
        move |_this, args, state, ctx| {
            let raw = arg_string(args, 0, ctx)?;
            let name = if raw.starts_with("--") { raw } else { raw.to_ascii_lowercase() };
            let mut decls = read_decls(&node_rp);
            let old = decls
                .declarations
                .iter()
                .rev()
                .find(|d| {
                    if name.starts_with("--") {
                        d.property == name
                    } else {
                        d.property.eq_ignore_ascii_case(&name)
                    }
                })
                .map(|d| d.raw_value.clone());
            match old {
                Some(old_value) => {
                    decls.remove(&name);
                    write_decls(state, &node_rp, ctx, &decls);
                    Ok(js_str(&old_value))
                }
                None => Ok(js_str("")),
            }
        },
    );
    let node_gpp = node.clone();
    set_method(
        target,
        ctx,
        state,
        "getPropertyPriority",
        1,
        move |_this, args, _state, _ctx| {
            let raw = arg_string(args, 0, _ctx)?;
            let name = if raw.starts_with("--") { raw } else { raw.to_ascii_lowercase() };
            let decls = read_decls(&node_gpp);
            match decls.get(&name) {
                Some(d) if d.important => Ok(js_str("important")),
                _ => Ok(js_str("")),
            }
        },
    );
    let node_item = node.clone();
    set_method(
        target,
        ctx,
        state,
        "item",
        1,
        move |_this, args, _state, ctx| {
            // MDN: no argument is a `TypeError`; an out-of-range
            // index returns `""`.
            if args.is_empty() {
                return Err(type_error("item() requires an index argument"));
            }
            let n = match args[0].to_number(ctx) {
                Ok(n) => n,
                Err(_) => 0.0,
            };
            let decls = read_decls(&node_item);
            if !n.is_finite() || n < 0.0 {
                return Ok(js_str(""));
            }
            match decls.declarations.get(n.trunc() as usize) {
                Some(d) => Ok(js_str(&d.property)),
                None => Ok(js_str("")),
            }
        },
    );
    Ok(())
}

/// Read the trap data off a trap's `target` argument
/// (`args[0]`): the target object + the shared `HostState` +
/// the element. Every trap starts here. Failing means the
/// proxy was built without its data — impossible through
/// `build_style_proxy`, so this is a `TypeError`, not a
/// silent fallback.
fn style_trap_data(
    args: &[BoaValue],
) -> Result<(JsObject, Rc<RefCell<HostState>>, NodeRef), BoaError> {
    let Some(target) = args.first().and_then(|v| v.as_object()) else {
        return Err(type_error("style proxy trap called without a target"));
    };
    let Some(data) = target.downcast_ref::<StyleTrapData>() else {
        return Err(type_error("style proxy target has no trap data"));
    };
    Ok((target.clone(), data.state.clone(), data.node.clone()))
}

/// `get` trap: the target's own properties (methods, `length`,
/// `cssText`) win; then a canonical index (the property name
/// at that index, `undefined` out of range); then a known
/// property name (camelCase or kebab — the current value, or
/// `""` when unset); then a property name present in the
/// element's own declarations (custom properties included);
/// anything else is `undefined`.
fn style_trap_get(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, _state, node) = style_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("style proxy get trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if target.has_property(JsString::from(key_str.as_str()), ctx)? {
            return target.get(pkey, ctx);
        }
        if let Some(idx) = canonical_index(&key_str) {
            let decls = read_decls(&node);
            return match decls.declarations.get(idx) {
                Some(d) => Ok(js_str(&d.property)),
                None => Ok(BoaValue::undefined()),
            };
        }
        if let Some(kebab) = kebab_for_key(&key_str) {
            let decls = read_decls(&node);
            return match decls.get(&kebab) {
                Some(d) => Ok(js_str(&d.raw_value)),
                None => Ok(js_str("")),
            };
        }
        let decls = read_decls(&node);
        if let Some(d) = decls
            .declarations
            .iter()
            .rev()
            .find(|d| d.property.eq_ignore_ascii_case(&key_str))
        {
            return Ok(js_str(&d.raw_value));
        }
        return Ok(BoaValue::undefined());
    }
    target.get(pkey, ctx)
}

/// `set` trap: the target's own properties forward to the
/// target (`cssText` writes, `length` has no setter, a method
/// name is shadowed); a canonical index is a silent no-op
/// (indexed properties are read-only); a custom property name
/// is a silent no-op (methods-only); a known property name
/// parses + validates the value (invalid = silent no-op, empty
/// = remove); anything else is a silent no-op.
fn style_trap_set(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, state, node) = style_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("style proxy set trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if target.has_property(JsString::from(key_str.as_str()), ctx)? {
            let value = args.get(2).cloned().unwrap_or_default();
            let ok = target.set(pkey, value, false, ctx)?;
            return Ok(BoaValue::from(ok));
        }
        if canonical_index(&key_str).is_some() {
            return Ok(BoaValue::from(true));
        }
        if key_str.starts_with("--") {
            return Ok(BoaValue::from(true));
        }
        if let Some(kebab) = kebab_for_key(&key_str) {
            let value = arg_string(args, 2, ctx)?;
            set_one(&state, &node, ctx, &kebab, &value, false);
        }
        return Ok(BoaValue::from(true));
    }
    let value = args.get(2).cloned().unwrap_or_default();
    let ok = target.set(pkey, value, false, ctx)?;
    Ok(BoaValue::from(ok))
}

/// `deleteProperty` trap: the target's own properties forward
/// to the target; a canonical index is a silent no-op; a known
/// property name present in the declarations is removed
/// (`removeProperty` semantics — the storage parallel);
/// anything else forwards to the target.
fn style_trap_delete(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, state, node) = style_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error(
            "style proxy delete trap called without a key",
        ));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if !target.has_property(JsString::from(key_str.as_str()), ctx)?
            && canonical_index(&key_str).is_none()
            && !key_str.starts_with("--")
        {
            if let Some(kebab) = kebab_for_key(&key_str) {
                let mut decls = read_decls(&node);
                if decls.remove(&kebab) {
                    write_decls(&state, &node, ctx, &decls);
                }
                return Ok(BoaValue::from(true));
            }
        }
    }
    let ok = target.delete_property_or_throw(pkey, ctx)?;
    Ok(BoaValue::from(ok))
}

/// `ownKeys` trap: the numeric indices only — the target's
/// own properties (methods, `length`, `cssText`) are
/// deliberately not listed, so `Object.keys(style)` is the
/// list-like surface (`["0", "1", ...]`), not Chrome's full
/// property-name enumeration.
fn style_trap_own_keys(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (_target, _state, node) = style_trap_data(args)?;
    let decls = read_decls(&node);
    let keys: Vec<BoaValue> = (0..decls.declarations.len())
        .map(|i| BoaValue::from(JsString::from(i.to_string())))
        .collect();
    Ok(BoaValue::from(JsArray::from_iter(keys, ctx)))
}

/// `getOwnPropertyDescriptor` trap: a canonical index reports
/// a plain enumerable/configurable/writable data descriptor
/// holding the property name at that index; anything else is
/// not an own property of the proxy (the target's own
/// properties are configurable, so reporting them absent
/// violates no invariant).
fn style_trap_get_own_property_descriptor(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (_target, _state, node) = style_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error(
            "style proxy descriptor trap called without a key",
        ));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if let Some(idx) = canonical_index(&key_str) {
            let decls = read_decls(&node);
            if let Some(d) = decls.declarations.get(idx) {
                let desc = ObjectInitializer::new(ctx).build();
                define_data(&desc, "value", js_str(&d.property), true, true, true, ctx)
                    .map_err(|e| type_error(e.to_string()))?;
                define_data(&desc, "writable", BoaValue::from(true), true, true, true, ctx)
                    .map_err(|e| type_error(e.to_string()))?;
                define_data(
                    &desc,
                    "enumerable",
                    BoaValue::from(true),
                    true,
                    true,
                    true,
                    ctx,
                )
                .map_err(|e| type_error(e.to_string()))?;
                define_data(
                    &desc,
                    "configurable",
                    BoaValue::from(true),
                    true,
                    true,
                    true,
                    ctx,
                )
                .map_err(|e| type_error(e.to_string()))?;
                return Ok(BoaValue::from(desc));
            }
        }
    }
    Ok(BoaValue::undefined())
}

/// `has` trap (the React requirement): the target's own
/// properties (methods, `length`, `cssText`); a canonical
/// index below `length`; every known property name (camelCase
/// or kebab, incl. `cssFloat`); the six React vendor names;
/// any name present in the element's own declarations
/// (custom properties included). False for everything else.
fn style_trap_has(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, _state, node) = style_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("style proxy has trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if target.has_property(JsString::from(key_str.as_str()), ctx)? {
            return Ok(BoaValue::from(true));
        }
        let decls = read_decls(&node);
        if let Some(idx) = canonical_index(&key_str) {
            if idx < decls.declarations.len() {
                return Ok(BoaValue::from(true));
            }
        }
        if kebab_for_key(&key_str).is_some() {
            return Ok(BoaValue::from(true));
        }
        if REACT_VENDOR_PROPS.contains(&key_str.as_str()) {
            return Ok(BoaValue::from(true));
        }
        if decls
            .declarations
            .iter()
            .any(|d| d.property.eq_ignore_ascii_case(&key_str))
        {
            return Ok(BoaValue::from(true));
        }
        return Ok(BoaValue::from(false));
    }
    let found = target.has_property(pkey, ctx)?;
    Ok(BoaValue::from(found))
}

// ---------------------------------------------------------------------------
// Pure-Rust helpers (unit-tested)
// ---------------------------------------------------------------------------

/// The camelCase name for every known property, in slot order.
/// (The `has` trap itself resolves by conversion, not by this
/// list — this is the unit-testable form of the same rule.)
#[cfg(test)]
pub(crate) fn known_camel_names() -> Vec<String> {
    let mut out: Vec<String> = PropertyId::all_known()
        .iter()
        .map(|p| kebab_to_camel(p.name()))
        .collect();
    out.push("cssFloat".to_string());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camel_round_trip() {
        for prop in PropertyId::all_known() {
            let kebab = prop.name();
            // kebab -> camel -> kebab is the identity on known
            // names (shorthand markers included).
            assert_eq!(camel_to_kebab(&kebab_to_camel(kebab)), kebab);
            assert_eq!(kebab_for_key(&kebab_to_camel(kebab)).as_deref(), Some(kebab));
        }
        assert_eq!(camel_to_kebab("cssFloat"), "float");
        assert_eq!(kebab_for_key("cssFloat").as_deref(), Some("float"));
        assert_eq!(kebab_for_key("COLOR").as_deref(), Some("color"));
        assert_eq!(kebab_for_key("background-color").as_deref(), Some("background-color"));
        // Vendor names are has-only: no kebab resolution.
        assert_eq!(kebab_for_key("WebkitAnimation"), None);
        assert_eq!(kebab_for_key("MozTransition"), None);
        // M265: animation/transition shorthands resolve.
        assert_eq!(kebab_for_key("animation").as_deref(), Some("animation"));
        // Custom properties are methods-only.
        assert_eq!(kebab_for_key("--my-var"), None);
        // Unknown names resolve to nothing.
        assert_eq!(kebab_for_key("foobar"), None);
        assert_eq!(kebab_for_key("notAProperty"), None);
    }

    #[test]
    fn trap_key_string_forms() {
        use boa_engine::property::NonMaxU32;
        // Boa turns a canonical numeric string into
        // `PropertyKey::Index` — the trap must see `"1"` either
        // way, or indexed access silently reads `undefined`.
        assert_eq!(
            trap_key_string(&PropertyKey::Index(NonMaxU32::new(1).unwrap())).as_deref(),
            Some("1")
        );
        assert_eq!(
            trap_key_string(&PropertyKey::Index(NonMaxU32::new(0).unwrap())).as_deref(),
            Some("0")
        );
        assert_eq!(
            trap_key_string(&PropertyKey::String(JsString::from("color"))).as_deref(),
            Some("color")
        );
    }

    #[test]
    fn canonical_index_forms() {
        assert_eq!(canonical_index("0"), Some(0));
        assert_eq!(canonical_index("12"), Some(12));
        assert_eq!(canonical_index("01"), None);
        assert_eq!(canonical_index("-1"), None);
        assert_eq!(canonical_index("1.5"), None);
        assert_eq!(canonical_index(""), None);
        assert_eq!(canonical_index("x"), None);
    }

    #[test]
    fn single_declaration_validation() {
        // Valid values parse + validate.
        let d = parse_single_declaration("color", "red").unwrap();
        assert!(declaration_valid(&d));
        let d = parse_single_declaration("width", "10px").unwrap();
        assert!(declaration_valid(&d));
        // Semantically invalid values are rejected (the parser
        // alone keeps them — validation is what drops them).
        let d = parse_single_declaration("color", "notacolor").unwrap();
        assert!(!declaration_valid(&d));
        let d = parse_single_declaration("width", "abc").unwrap();
        assert!(!declaration_valid(&d));
        let d = parse_single_declaration("opacity", "2").unwrap();
        assert!(!declaration_valid(&d));
        // A `;` in the value parses into two declarations.
        assert!(parse_single_declaration("color", "red; background: blue").is_none());
        // Shorthands validate through expansion.
        let d = parse_single_declaration("margin", "1px 2px").unwrap();
        assert!(declaration_valid(&d));
        let d = parse_single_declaration("margin", "bogus").unwrap();
        assert!(!declaration_valid(&d));
        let d = parse_single_declaration("border", "1px solid red").unwrap();
        assert!(declaration_valid(&d));
        let d = parse_single_declaration("border", "bogus").unwrap();
        assert!(!declaration_valid(&d));
        let d = parse_single_declaration("flex", "1 2 10px").unwrap();
        assert!(declaration_valid(&d));
        let d = parse_single_declaration("flex", "bogus").unwrap();
        assert!(!declaration_valid(&d));
        // `float` is special-cased (not a PropertyId).
        let d = parse_single_declaration("float", "left").unwrap();
        assert!(declaration_valid(&d));
        let d = parse_single_declaration("float", "bogus").unwrap();
        assert!(!declaration_valid(&d));
        // Custom properties accept anything parsed.
        let d = parse_single_declaration("--my-var", "1px solid whatever").unwrap();
        assert!(declaration_valid(&d));
        // calc() validates where the type fits.
        let d = parse_single_declaration("width", "calc(100% - 20px)").unwrap();
        assert!(declaration_valid(&d));
        let d = parse_single_declaration("width", "calc(1px +)").unwrap();
        assert!(!declaration_valid(&d));
    }

    #[test]
    fn known_camel_names_cover_all() {
        let names = known_camel_names();
        assert_eq!(names.len(), PropertyId::KNOWN_SLOT_COUNT + 1);
        assert!(names.contains(&"backgroundColor".to_string()));
        assert!(names.contains(&"cssFloat".to_string()));
        assert!(names.contains(&"gridTemplateColumns".to_string()));
        assert!(names.contains(&"marginTop".to_string()));
    }
}
