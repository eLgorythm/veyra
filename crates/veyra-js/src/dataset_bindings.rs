//! `HTMLElement.dataset` (M230): a live `DOMStringMap`-like
//! object, one per element, over the element's `data-*`
//! attributes (HTML Standard §3.2.6.7 / DOMStringMap).
//!
//! Mechanism (the M132 `Element.classList` cached-proxy
//! precedent): a `JsProxy` with six traps, trap data =
//! `HostState` + the element's `NodeRef`, and every trap
//! re-reads the element's attributes at call time, so the
//! object is live even if attributes are set directly via
//! `setAttribute` / `removeAttribute`. No cross-tab leak:
//! per-tab runtimes, no statics; the proxy is cached per
//! element in `__veyra_refs`, keyed by the node's address,
//! so `el.dataset === el.dataset`.
//!
//! Spec rules implemented:
//! - Named getter: property `fooBar` reads attribute
//!   `data-foo-bar` (insert `-` before each ASCII uppercase,
//!   lower-case it); absent attribute → the property does
//!   not exist (`undefined`, and prototype members such as
//!   `constructor` / `toString` show through). A present
//!   `data-*` attribute shadows the prototype member of the
//!   same converted name, like Chrome.
//! - Named setter: a property name containing `-` followed
//!   by an ASCII lowercase letter throws a `SyntaxError`
//!   DOMException; otherwise the value (stringified) is
//!   written to the converted `data-*` attribute, recording
//!   an Attributes `MutationEvent` like `setAttribute`.
//! - Named deleter: removes the converted attribute and
//!   returns true (also when it was absent).
//! - Supported property names (enumeration): for each
//!   attribute whose name starts with `data-` and is longer
//!   than `data-`, strip the prefix and convert each `-`
//!   followed by an ASCII lowercase letter to the uppercase
//!   letter; attribute order is preserved, duplicates (two
//!   attributes converting to the same name, only possible
//!   for foreign elements) are reported once.
//! - Descriptors for supported names are plain
//!   writable/enumerable/configurable data descriptors
//!   holding the current attribute value.
//!
//! Deliberate deviations, recorded honestly:
//! - The accessor lives on `HTMLElement.prototype` and
//!   `SVGElement.prototype` (both carry `dataset` in the
//!   standards); plain `Element` (e.g. MathML) reads
//!   `undefined`, as in Chrome.
//! - `Object.defineProperty` on the map is not trapped
//!   (no `defineProperty` trap in the six-trap precedent);
//!   it defines an expando on the target that the named
//!   getter then shadows only when the attribute exists.
//!   Assigning through the setter is the spec path.
//! - Symbol keys fall through to the target/prototype
//!   (`Symbol.toStringTag` = `"DOMStringMap"`).

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{
    Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue,
};
use boa_engine::object::{builtins::{JsArray, JsProxy}, ObjectInitializer};
use boa_engine::property::PropertyKey;
use boa_gc::{custom_trace, Finalize, Trace};

use veyra_dom::{NodeKind, NodeRef};

use crate::bindings::{
    construct_dom_exception, define_data, get_from_refs, js_str, mark_mutated,
    record_dom_mutation, store_in_refs, type_error,
};
use crate::observer::MutationEvent;
use crate::runtime::HostState;

/// Trap data for one dataset proxy: the shared `HostState` +
/// the element. The empty `Trace` is sound on the same
/// justification as `ClassListTrapData`: `HostState` holds
/// no GC-managed pointer not reachable from the realm's own
/// roots, the `NodeRef` is plain Rust data, and the data
/// lives exactly as long as its realm.
pub(crate) struct DatasetTrapData {
    pub state: Rc<RefCell<HostState>>,
    pub node: NodeRef,
}

unsafe impl Trace for DatasetTrapData {
    custom_trace!(this, _mark, {});
}

impl Finalize for DatasetTrapData {}

impl boa_engine::JsData for DatasetTrapData {}

// ---------------------------------------------------------------------------
// Pure helpers (unit-tested)
// ---------------------------------------------------------------------------

/// Property name → attribute name (HTML named setter/getter
/// conversion): `data-` + the name with `-` inserted before
/// each ASCII uppercase letter, that letter lower-cased.
/// `fooBar` → `data-foo-bar`, `foo` → `data-foo`,
/// `Foo` → `data--foo`.
fn attr_name_for(prop: &str) -> String {
    let mut out = String::with_capacity(prop.len() + 5);
    out.push_str("data-");
    for c in prop.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// Attribute name → supported property name, or `None` when
/// the attribute is not a `data-*` attribute with a
/// non-empty suffix. Each `-` followed by an ASCII
/// lowercase letter becomes that letter upper-cased; other
/// `-` are kept. `data-foo-bar` → `fooBar`,
/// `data--foo` → `Foo`, `data-x-` → `x-`.
fn prop_name_for(attr: &str) -> Option<String> {
    let rest = attr.strip_prefix("data-")?;
    if rest.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(rest.len());
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '-' {
            match chars.peek() {
                Some(next) if next.is_ascii_lowercase() => {
                    out.push(next.to_ascii_uppercase());
                    chars.next();
                }
                _ => out.push('-'),
            }
        } else {
            out.push(c);
        }
    }
    Some(out)
}

/// The named setter's validity rule: a `-` followed by an
/// ASCII lowercase letter is a `SyntaxError` (such a name
/// could not round-trip through the attribute form).
fn setter_name_invalid(prop: &str) -> bool {
    let bytes = prop.as_bytes();
    bytes
        .windows(2)
        .any(|w| w[0] == b'-' && w[1].is_ascii_lowercase())
}

/// The element's current `data-*` attributes as
/// (property name, attribute name, value) triples, in
/// attribute order, first conversion winning on duplicates.
fn data_entries(node: &NodeRef) -> Vec<(String, String, String)> {
    let borrowed = node.borrow();
    let NodeKind::Element(data) = &borrowed.kind else {
        return Vec::new();
    };
    let mut out: Vec<(String, String, String)> = Vec::new();
    for veyra_dom::Attr { name, value, .. } in &data.attributes {
        if let Some(prop) = prop_name_for(name) {
            if !out.iter().any(|(p, _, _)| *p == prop) {
                out.push((prop, name.clone(), value.clone()));
            }
        }
    }
    out
}

/// The current value of the `data-*` attribute for a
/// property name, or `None` when absent. Exact attribute
/// match (attribute names are already lower-cased for HTML
/// elements; foreign elements keep case, and the converted
/// name is lower-case by construction).
fn data_value(node: &NodeRef, prop: &str) -> Option<String> {
    // WPT PR 63341: invalid names never match the named
    // getter (dataset["foo-bar"] is undefined even when
    // data-foo-bar exists; dataset.fooBar is the name).
    if prop.is_empty() || setter_name_invalid(prop) {
        return None;
    }
    let attr = attr_name_for(prop);
    node.borrow().get_attribute(&attr).map(|v| v.to_string())
}

/// Write one `data-*` attribute (named setter), recording
/// an Attributes `MutationEvent` like `setAttribute`;
/// skipped entirely when the value did not change.
fn write_data_attr(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
    prop: &str,
    value: &str,
) {
    let attr = attr_name_for(prop);
    let old = node.borrow().get_attribute(&attr).map(|v| v.to_string());
    if old.as_deref() == Some(value) {
        return;
    }
    node.borrow_mut().set_attribute(&attr, value);
    mark_mutated(state);
    record_dom_mutation(
        state,
        ctx,
        MutationEvent::Attributes {
            target: node.clone(),
            name: attr,
            old_value: old,
        },
    );
}

/// Remove one `data-*` attribute (named deleter), recording
/// an Attributes `MutationEvent` when it existed.
fn remove_data_attr(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
    prop: &str,
) {
    if prop.is_empty() || setter_name_invalid(prop) {
        return;
    }
    let attr = attr_name_for(prop);
    let old = node.borrow().get_attribute(&attr).map(|v| v.to_string());
    if old.is_none() {
        return;
    }
    node.borrow_mut().remove_attribute(&attr);
    mark_mutated(state);
    record_dom_mutation(
        state,
        ctx,
        MutationEvent::Attributes {
            target: node.clone(),
            name: attr,
            old_value: old,
        },
    );
}

/// A trap key as its canonical string form (the M95 lesson:
/// Boa turns canonical numeric strings into
/// `PropertyKey::Index`). Symbols return `None`.
fn trap_key_string(pkey: &PropertyKey) -> Option<String> {
    match pkey {
        PropertyKey::String(name) => Some(name.to_std_string_lossy()),
        PropertyKey::Index(idx) => Some(idx.get().to_string()),
        PropertyKey::Symbol(_) => None,
    }
}

// ---------------------------------------------------------------------------
// The proxy
// ---------------------------------------------------------------------------

/// `HTMLElement.dataset` for one element: the cached proxy
/// from `__veyra_refs` (keyed by the node's address), or a
/// fresh one.
pub(crate) fn element_dataset(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let key = format!("__dataset_{:p}", Rc::as_ptr(node));
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        return Ok(BoaValue::from(obj));
    }
    let proxy = build_dataset_proxy(state, node, ctx)?;
    store_in_refs(state, &key, BoaValue::from(proxy.clone()), ctx);
    Ok(BoaValue::from(proxy))
}

/// The shared `DOMStringMap.prototype` (empty apart from
/// the toStringTag; the named properties are virtual, on
/// the proxy). Created lazily, stored in `__veyra_refs` so
/// the `DOMStringMap` constructor installed by
/// `install_globals` can wire its `prototype` to the same
/// object (the M194 refs-proto rule).
pub(crate) fn dataset_proto(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> JsObject {
    if let Some(p) =
        get_from_refs(state, "__element_dataset_proto", ctx).and_then(|v| v.as_object())
    {
        return p;
    }
    let p = ObjectInitializer::new(ctx).build();
    crate::bindings::set_to_string_tag(&p, "DOMStringMap", ctx);
    store_in_refs(
        state,
        "__element_dataset_proto",
        BoaValue::from(p.clone()),
        ctx,
    );
    p
}

/// Build one dataset proxy: the shared proto, a target
/// carrying only the trap data (all target properties stay
/// configurable/absent, so the traps may report the virtual
/// named properties without violating a proxy invariant),
/// and the six traps.
fn build_dataset_proxy(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
) -> Result<JsObject, BoaError> {
    let proto = dataset_proto(state, ctx);
    let target = ObjectInitializer::with_native_data_and_proto(
        DatasetTrapData {
            state: state.clone(),
            node: node.clone(),
        },
        proto,
        ctx,
    )
    .build();
    let proxy = JsProxy::builder(target)
        .get(dataset_trap_get)
        .set(dataset_trap_set)
        .delete_property(dataset_trap_delete)
        .own_keys(dataset_trap_own_keys)
        .get_own_property_descriptor(dataset_trap_get_own_property_descriptor)
        .has(dataset_trap_has)
        .build(ctx)?;
    Ok(JsObject::from(proxy))
}

/// Read the trap data off a trap's `target` argument.
fn dataset_trap_data(
    args: &[BoaValue],
) -> Result<(JsObject, Rc<RefCell<HostState>>, NodeRef), BoaError> {
    let Some(target) = args.first().and_then(|v| v.as_object()) else {
        return Err(type_error("dataset proxy trap called without a target"));
    };
    let Some(data) = target.downcast_ref::<DatasetTrapData>() else {
        return Err(type_error("dataset proxy target has no trap data"));
    };
    Ok((target.clone(), data.state.clone(), data.node.clone()))
}

/// `get` trap: a present `data-*` attribute wins (shadowing
/// prototype members); otherwise the target/prototype chain
/// answers (`constructor`, `toString`, symbols, expandos).
fn dataset_trap_get(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, _state, node) = dataset_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("dataset proxy get trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if let Some(value) = data_value(&node, &key_str) {
            return Ok(js_str(&value));
        }
    }
    target.get(pkey, ctx)
}

/// `set` trap: the named setter. Invalid names (`-` +
/// lowercase) throw a `SyntaxError` DOMException; symbol
/// keys forward to the target. The value is stringified
/// (WebIDL `DOMString`).
fn dataset_trap_set(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, state, node) = dataset_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("dataset proxy set trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if setter_name_invalid(&key_str) {
            // A real DOMException (HTML spec), not the JS
            // SyntaxError: `construct_dom_exception` directly,
            // since `throw_named` deliberately routes
            // "SyntaxError" to a named Error (M175).
            let exc = construct_dom_exception(
                ctx,
                "SyntaxError",
                &format!(
                    "'{key_str}' is not a valid property name for a DOMStringMap."
                ),
            )?;
            return Err(BoaError::from_opaque(exc));
        }
        let value = args
            .get(2)
            .cloned()
            .unwrap_or_default()
            .to_string(ctx)?
            .to_std_string_lossy();
        write_data_attr(&state, &node, ctx, &key_str, &value);
        // M251: attributeChangedCallback for custom elements
        // (proxy traps bypass the native-call wrapper drain).
        crate::custom_elements::process_all(&state, ctx);
        return Ok(BoaValue::from(true));
    }
    let value = args.get(2).cloned().unwrap_or_default();
    let ok = target.set(pkey, value, false, ctx)?;
    Ok(BoaValue::from(ok))
}

/// `deleteProperty` trap: the named deleter — removes the
/// converted attribute, always reports success. Symbol
/// keys forward to the target.
fn dataset_trap_delete(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, state, node) = dataset_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error(
            "dataset proxy delete trap called without a key",
        ));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        remove_data_attr(&state, &node, ctx, &key_str);
        crate::custom_elements::process_all(&state, ctx);
        return Ok(BoaValue::from(true));
    }
    let ok = target.delete_property_or_throw(pkey, ctx)?;
    Ok(BoaValue::from(ok))
}

/// `ownKeys` trap: the supported property names, in
/// attribute order.
fn dataset_trap_own_keys(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (_target, _state, node) = dataset_trap_data(args)?;
    let keys: Vec<BoaValue> = data_entries(&node)
        .into_iter()
        .map(|(prop, _, _)| BoaValue::from(JsString::from(prop)))
        .collect();
    Ok(BoaValue::from(JsArray::from_iter(keys, ctx)))
}

/// `getOwnPropertyDescriptor` trap: a supported name
/// reports a plain writable/enumerable/configurable data
/// descriptor holding the current value; anything else is
/// not an own property of the proxy.
fn dataset_trap_get_own_property_descriptor(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (_target, _state, node) = dataset_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error(
            "dataset proxy descriptor trap called without a key",
        ));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if let Some(value) = data_value(&node, &key_str) {
            let desc = ObjectInitializer::new(ctx).build();
            for (field, field_value) in [
                ("value", js_str(&value)),
                ("writable", BoaValue::from(true)),
                ("enumerable", BoaValue::from(true)),
                ("configurable", BoaValue::from(true)),
            ] {
                define_data(&desc, field, field_value, true, true, true, ctx)
                    .map_err(|e| type_error(e.to_string()))?;
            }
            return Ok(BoaValue::from(desc));
        }
    }
    Ok(BoaValue::undefined())
}

/// `has` trap: a present `data-*` attribute, or anything
/// the target/prototype chain has.
fn dataset_trap_has(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, _state, node) = dataset_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("dataset proxy has trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if data_value(&node, &key_str).is_some() {
            return Ok(BoaValue::from(true));
        }
    }
    let found = target.has_property(pkey, ctx)?;
    Ok(BoaValue::from(found))
}

// ---------------------------------------------------------------------------
// Pure-Rust helpers (unit-tested)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prop_to_attr_conversion() {
        assert_eq!(attr_name_for("foo"), "data-foo");
        assert_eq!(attr_name_for("fooBar"), "data-foo-bar");
        assert_eq!(attr_name_for("fooBarBaz"), "data-foo-bar-baz");
        assert_eq!(attr_name_for("Foo"), "data--foo");
        assert_eq!(attr_name_for("a1B2"), "data-a1-b2");
        assert_eq!(attr_name_for(""), "data-");
    }

    #[test]
    fn attr_to_prop_conversion() {
        assert_eq!(prop_name_for("data-foo").as_deref(), Some("foo"));
        assert_eq!(prop_name_for("data-foo-bar").as_deref(), Some("fooBar"));
        assert_eq!(prop_name_for("data--foo").as_deref(), Some("Foo"));
        assert_eq!(prop_name_for("data-x-").as_deref(), Some("x-"));
        assert_eq!(prop_name_for("data-1a").as_deref(), Some("1a"));
        assert_eq!(prop_name_for("data-"), None);
        assert_eq!(prop_name_for("data"), None);
        assert_eq!(prop_name_for("class"), None);
        assert_eq!(prop_name_for("x-data-foo"), None);
    }

    #[test]
    fn setter_name_validity() {
        assert!(setter_name_invalid("foo-bar"));
        assert!(setter_name_invalid("-a"));
        assert!(!setter_name_invalid("fooBar"));
        assert!(!setter_name_invalid("foo-"));
        assert!(!setter_name_invalid("foo-1"));
        assert!(!setter_name_invalid("foo-Bar"));
        assert!(!setter_name_invalid(""));
    }

    #[test]
    fn entries_live_over_attributes() {
        use veyra_dom::Node;
        let node = Node::element("div");
        node.borrow_mut().set_attribute("data-foo-bar", "1");
        node.borrow_mut().set_attribute("class", "x");
        node.borrow_mut().set_attribute("data-baz", "2");
        node.borrow_mut().set_attribute("data-", "skip");
        let entries = data_entries(&node);
        assert_eq!(
            entries
                .iter()
                .map(|(p, _, v)| (p.as_str(), v.as_str()))
                .collect::<Vec<_>>(),
            vec![("fooBar", "1"), ("baz", "2")]
        );
        assert_eq!(data_value(&node, "fooBar").as_deref(), Some("1"));
        assert_eq!(data_value(&node, "missing"), None);
        node.borrow_mut().remove_attribute("data-baz");
        assert_eq!(data_entries(&node).len(), 1);
    }
}
