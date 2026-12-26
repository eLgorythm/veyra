//! M242: real `Attr` objects + live `NamedNodeMap`
//! (`Element.attributes`).
//!
//! Before M242 `attributes` was a snapshot plain object and
//! `getNamedItem` returned a fresh `{name, value}` literal —
//! not an `Attr`, not live, no `instanceof` anything. Now:
//! - `Attr` wrappers chain to `Attr.prototype` →
//!   `Node.prototype` → `EventTarget.prototype`, cached per
//!   (element, name) in `__veyra_refs` so identity holds
//!   (`el.attributes[0] === el.attributes.getNamedItem('id')`).
//!   The value is read live from the owner element; when the
//!   attribute is removed the Attr keeps its last value
//!   (detached), and `ownerElement` reads null.
//! - `NamedNodeMap` is a cached live proxy per element
//!   (classList pattern): `length`, indexed + named getters,
//!   `item`, `getNamedItem`, `setNamedItem`,
//!   `removeNamedItem`, and the NS variants for the null
//!   namespace (Veyra attributes carry no namespace; a
//!   non-null namespace lookup honestly finds nothing).
//!
//! Honest remainders: an Attr is a JS-side wrapper, not a
//! `veyra-dom` node kind — `Node.prototype` methods called
//! on it throw TypeError (brand), while the Attr proto
//! carries the Node-shaped accessors scripts read
//! (`nodeType` 2, `nodeName`, `nodeValue`, `textContent`,
//! `parentNode` null, `ownerDocument`, empty `childNodes`).
//! Removing and re-adding an attribute reuses the cached
//! Attr object where the spec mints a new one.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::builtins::{JsArray, JsProxy};
use boa_engine::object::ObjectInitializer;
use boa_engine::property::PropertyKey;
use boa_engine::{
    Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue,
};
use boa_gc::{custom_trace, Finalize, Trace};

use veyra_dom::{NodeKind, NodeRef};

use crate::bindings::{
    arg_string, define_accessor, define_data, get_from_refs, js_str, mark_mutated, native_fn,
    record_dom_mutation, set_method, store_in_refs, throw_dom_exception, type_error, wrap_node,
};
use crate::observer::MutationEvent;
use crate::runtime::{HostState, JsError};

/// JS projection of one attribute. `owner` is the element
/// while attached; `detached_value` is the last value when
/// the attribute was removed (or before `setNamedItem`
/// attaches an Attr minted elsewhere — only reachable via
/// `removeNamedItem` today, there is no createAttribute in
/// scope).
pub(crate) struct AttrData {
    pub owner: RefCell<Option<NodeRef>>,
    pub name: String,
    /// M246: namespace URI (None = null namespace).
    pub namespace: RefCell<Option<String>>,
    pub detached_value: RefCell<String>,
}

unsafe impl Trace for AttrData {
    custom_trace!(this, _mark, {});
}
impl Finalize for AttrData {}
impl boa_engine::JsData for AttrData {}

fn this_attr(this: &BoaValue) -> Result<JsObject, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-Attr object"));
    };
    if obj.downcast_ref::<AttrData>().is_none() {
        return Err(type_error("method called on a non-Attr object"));
    }
    Ok(obj)
}

fn attr_value(data: &AttrData) -> String {
    if let Some(owner) = data.owner.borrow().as_ref() {
        if let Some(value) = owner.borrow().get_attribute(&data.name) {
            return value.to_string();
        }
    }
    data.detached_value.borrow().clone()
}

fn attr_attached(data: &AttrData) -> Option<NodeRef> {
    let owner = data.owner.borrow().clone()?;
    if owner.borrow().get_attribute(&data.name).is_some() {
        Some(owner)
    } else {
        None
    }
}

/// Set an attribute through the Attr/map path: write +
/// mark mutated + MutationObserver attributes record (the
/// `setAttribute` shape).
fn set_attr_value(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    element: &NodeRef,
    name: &str,
    value: &str,
) {
    let old_value = element.borrow().get_attribute(name).map(|v| v.to_string());
    element.borrow_mut().set_attribute(name, value);
    mark_mutated(state);
    if old_value.as_deref() != Some(value) {
        record_dom_mutation(
            state,
            ctx,
            MutationEvent::Attributes {
                target: element.clone(),
                name: name.to_string(),
                old_value,
            },
        );
    }
}

fn remove_attr_value(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    element: &NodeRef,
    name: &str,
) -> Option<String> {
    let old_value = element.borrow().get_attribute(name).map(|v| v.to_string())?;
    element.borrow_mut().remove_attribute(name);
    mark_mutated(state);
    record_dom_mutation(
        state,
        ctx,
        MutationEvent::Attributes {
            target: element.clone(),
            name: name.to_string(),
            old_value: Some(old_value.clone()),
        },
    );
    Some(old_value)
}

/// The cached Attr wrapper for (element, name), minting it
/// on first access. The cache holds the wrapper and the
/// wrapper holds the element, so the address key cannot be
/// reused while the entry lives (classList pattern).
pub(crate) fn wrap_attr(
    state: &Rc<RefCell<HostState>>,
    element: &NodeRef,
    name: &str,
    ctx: &mut Context,
) -> JsObject {
    let key = format!("__attr_{:p}_{name}", Rc::as_ptr(element));
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        // Re-attach bookkeeping if it was detached by a
        // removal and the attribute exists again.
        if let Some(data) = obj.downcast_ref::<AttrData>() {
            if data.owner.borrow().is_none()
                && element.borrow().get_attribute(name).is_some()
            {
                *data.owner.borrow_mut() = Some(element.clone());
            }
        }
        return obj;
    }
    let proto = get_from_refs(state, "__attr_proto", ctx)
        .and_then(|v| v.as_object())
        .expect("Attr prototype not installed");
    let (value, namespace) = match &element.borrow().kind {
        NodeKind::Element(data) => data
            .attributes
            .iter()
            .find(|a| a.name == name)
            .map(|a| (a.value.clone(), a.namespace.clone()))
            .unwrap_or_default(),
        _ => (String::new(), None),
    };
    let obj = ObjectInitializer::with_native_data_and_proto(
        AttrData {
            owner: RefCell::new(Some(element.clone())),
            name: name.to_string(),
            namespace: RefCell::new(namespace),
            detached_value: RefCell::new(value),
        },
        proto,
        ctx,
    )
    .build();
    store_in_refs(state, &key, BoaValue::from(obj.clone()), ctx);
    obj
}

/// Members on `Attr.prototype` (chain: Node → EventTarget).
pub(crate) fn install_attr_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let get = native_fn(ctx, "get name", 0, state, |this, _args, _state, _ctx| {
        let obj = this_attr(this)?;
        { let name = obj.downcast_ref::<AttrData>().unwrap().name.clone(); Ok(js_str(&name)) }
    });
    define_accessor(proto, "name", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get localName", 0, state, |this, _args, _state, _ctx| {
        let obj = this_attr(this)?;
        let name = obj.downcast_ref::<AttrData>().unwrap().name.clone();
        Ok(js_str(name.split_once(':').map(|(_, l)| l).unwrap_or(&name)))
    });
    define_accessor(proto, "localName", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get prefix", 0, state, |this, _args, _s, _c| {
        let obj = this_attr(this)?;
        let name = obj.downcast_ref::<AttrData>().unwrap().name.clone();
        match name.split_once(':') {
            Some((prefix, _)) => Ok(js_str(prefix)),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(proto, "prefix", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get namespaceURI", 0, state, |this, _args, _s, _c| {
        let obj = this_attr(this)?;
        let ns = obj.downcast_ref::<AttrData>().unwrap().namespace.borrow().clone();
        match ns {
            Some(ns) => Ok(js_str(&ns)),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(proto, "namespaceURI", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get specified", 0, state, |this, _args, _s, _c| {
        this_attr(this)?;
        Ok(BoaValue::from(true))
    });
    define_accessor(proto, "specified", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get ownerElement", 0, state, |this, _args, state, ctx| {
        let obj = this_attr(this)?;
        let data = obj.downcast_ref::<AttrData>().unwrap();
        match attr_attached(&data) {
            Some(owner) => Ok(BoaValue::from(wrap_node(&owner, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(proto, "ownerElement", Some(get), None, ctx)?;
    // value / nodeValue / textContent share get+set.
    for prop in ["value", "nodeValue", "textContent"] {
        let get = native_fn(ctx, &format!("get {prop}"), 0, state, |this, _a, _s, _c| {
            let obj = this_attr(this)?;
            { let v = attr_value(&obj.downcast_ref::<AttrData>().unwrap()); Ok(js_str(&v)) }
        });
        let set = native_fn(ctx, &format!("set {prop}"), 1, state, |this, args, state, ctx| {
            let obj = this_attr(this)?;
            let value = arg_string(args, 0, ctx)?;
            let (owner, name) = {
                let data = obj.downcast_ref::<AttrData>().unwrap();
                *data.detached_value.borrow_mut() = value.clone();
                (attr_attached(&data), data.name.clone())
            };
            if let Some(owner) = owner {
                set_attr_value(state, ctx, &owner, &name, &value);
            }
            Ok(BoaValue::undefined())
        });
        define_accessor(proto, prop, Some(get), Some(set), ctx)?;
    }
    let get = native_fn(ctx, "get nodeType", 0, state, |this, _a, _s, _c| {
        this_attr(this)?;
        Ok(BoaValue::from(2.0))
    });
    define_accessor(proto, "nodeType", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get nodeName", 0, state, |this, _a, _s, _c| {
        let obj = this_attr(this)?;
        { let name = obj.downcast_ref::<AttrData>().unwrap().name.clone(); Ok(js_str(&name)) }
    });
    define_accessor(proto, "nodeName", Some(get), None, ctx)?;
    for prop in ["parentNode", "parentElement"] {
        let get = native_fn(ctx, &format!("get {prop}"), 0, state, |this, _a, _s, _c| {
            this_attr(this)?;
            Ok(BoaValue::null())
        });
        define_accessor(proto, prop, Some(get), None, ctx)?;
    }
    let get = native_fn(ctx, "get ownerDocument", 0, state, |this, _a, state, ctx| {
        this_attr(this)?;
        let doc = state.borrow().shared.borrow().document_root.clone();
        Ok(BoaValue::from(wrap_node(&doc, ctx, state)))
    });
    define_accessor(proto, "ownerDocument", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get childNodes", 0, state, |this, _a, state, ctx| {
        this_attr(this)?;
        crate::collection_bindings::static_node_list(state, Vec::new(), ctx)
    });
    define_accessor(proto, "childNodes", Some(get), None, ctx)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// NamedNodeMap live proxy
// ---------------------------------------------------------------------------

pub(crate) fn named_node_map_proto(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> JsObject {
    if let Some(p) = get_from_refs(state, "__named_node_map_proto", ctx)
        .and_then(|v| v.as_object())
    {
        return p;
    }
    let proto = ObjectInitializer::new(ctx).build();
    crate::bindings::set_to_string_tag(&proto, "NamedNodeMap", ctx);
    store_in_refs(
        state,
        "__named_node_map_proto",
        BoaValue::from(proto.clone()),
        ctx,
    );
    proto
}

fn attrs_of(node: &NodeRef) -> Vec<veyra_dom::Attr> {
    match &node.borrow().kind {
        NodeKind::Element(data) => data.attributes.clone(),
        _ => Vec::new(),
    }
}

fn trap_key_string(key: &PropertyKey) -> Option<String> {
    match key {
        PropertyKey::String(s) => Some(s.to_std_string_lossy()),
        PropertyKey::Index(idx) => Some(idx.get().to_string()),
        PropertyKey::Symbol(_) => None,
    }
}

fn canonical_index(key: &str) -> Option<usize> {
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

// Trap data carries HostState (wrap_attr's identity cache
// needs it in the indexed/named get trap) — the classList
// precedent.
struct NamedNodeMapTrapData {
    state: Rc<RefCell<HostState>>,
    node: NodeRef,
}

unsafe impl Trace for NamedNodeMapTrapData {
    custom_trace!(this, _mark, {});
}
impl Finalize for NamedNodeMapTrapData {}
impl boa_engine::JsData for NamedNodeMapTrapData {}

fn trap_data(args: &[BoaValue]) -> Result<(JsObject, Rc<RefCell<HostState>>, NodeRef), BoaError> {
    let target = args
        .first()
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("NamedNodeMap trap without a target"))?;
    let data = target
        .downcast_ref::<NamedNodeMapTrapData>()
        .ok_or_else(|| type_error("NamedNodeMap target has no trap data"))?;
    Ok((target.clone(), data.state.clone(), data.node.clone()))
}

fn map_trap_get(_this: &BoaValue, args: &[BoaValue], ctx: &mut Context) -> Result<BoaValue, BoaError> {
    let (target, state, node) = trap_data(args)?;
    let key = args
        .get(1)
        .ok_or_else(|| type_error("NamedNodeMap get trap without a key"))?;
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if target.has_property(JsString::from(key_str.as_str()), ctx)? {
            return target.get(pkey, ctx);
        }
        let attrs = attrs_of(&node);
        if let Some(idx) = canonical_index(&key_str) {
            return Ok(match attrs.get(idx) {
                Some(a) => BoaValue::from(wrap_attr(&state, &node, &a.name, ctx)),
                None => BoaValue::undefined(),
            });
        }
        // Named getter (lowercased for HTML elements, the
        // getAttribute convention).
        let name = key_str.to_ascii_lowercase();
        if attrs.iter().any(|a| a.name == name) {
            return Ok(BoaValue::from(wrap_attr(&state, &node, &name, ctx)));
        }
        return Ok(BoaValue::undefined());
    }
    target.get(pkey, ctx)
}

fn map_trap_has(_this: &BoaValue, args: &[BoaValue], ctx: &mut Context) -> Result<BoaValue, BoaError> {
    let (target, _state, node) = trap_data(args)?;
    let key = args
        .get(1)
        .ok_or_else(|| type_error("NamedNodeMap has trap without a key"))?;
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if target.has_property(JsString::from(key_str.as_str()), ctx)? {
            return Ok(BoaValue::from(true));
        }
        let attrs = attrs_of(&node);
        if let Some(idx) = canonical_index(&key_str) {
            return Ok(BoaValue::from(idx < attrs.len()));
        }
        let name = key_str.to_ascii_lowercase();
        return Ok(BoaValue::from(attrs.iter().any(|a| a.name == name)));
    }
    Ok(BoaValue::from(target.has_property(pkey, ctx)?))
}

fn map_trap_own_keys(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (_target, _state, node) = trap_data(args)?;
    let attrs = attrs_of(&node);
    let mut keys: Vec<BoaValue> = (0..attrs.len())
        .map(|i| BoaValue::from(JsString::from(i.to_string())))
        .collect();
    for a in &attrs {
        let name = &a.name;
        if canonical_index(name).is_none() {
            keys.push(BoaValue::from(JsString::from(name.as_str())));
        }
    }
    Ok(BoaValue::from(JsArray::from_iter(keys, ctx)))
}

fn map_trap_descriptor(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (_target, state, node) = trap_data(args)?;
    let key = args
        .get(1)
        .ok_or_else(|| type_error("NamedNodeMap descriptor trap without a key"))?;
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        let attrs = attrs_of(&node);
        let found = match canonical_index(&key_str) {
            Some(idx) => attrs.get(idx).map(|a| a.name.clone()),
            None => {
                let name = key_str.to_ascii_lowercase();
                attrs.iter().find(|a| a.name == name).map(|a| a.name.clone())
            }
        };
        if let Some(name) = found {
            let desc = ObjectInitializer::new(ctx).build();
            for (field, value) in [
                ("value", BoaValue::from(wrap_attr(&state, &node, &name, ctx))),
                ("writable", BoaValue::from(true)),
                ("enumerable", BoaValue::from(true)),
                ("configurable", BoaValue::from(true)),
            ] {
                define_data(&desc, field, value, true, true, true, ctx)
                    .map_err(|e| type_error(e.to_string()))?;
            }
            return Ok(BoaValue::from(desc));
        }
    }
    Ok(BoaValue::undefined())
}

/// `Element.attributes` for one element: the cached live
/// proxy (identity: `el.attributes === el.attributes`).
pub(crate) fn element_attributes(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let key = format!("__attributes_{:p}", Rc::as_ptr(node));
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        return Ok(BoaValue::from(obj));
    }
    let proto = named_node_map_proto(state, ctx);
    let target = ObjectInitializer::with_native_data_and_proto(
        NamedNodeMapTrapData {
            state: state.clone(),
            node: node.clone(),
        },
        proto,
        ctx,
    )
    .build();
    install_map_members(&target, ctx, state, node)?;
    let proxy = JsProxy::builder(target)
        .get(map_trap_get)
        .has(map_trap_has)
        .own_keys(map_trap_own_keys)
        .get_own_property_descriptor(map_trap_descriptor)
        .build(ctx)?;
    let obj = JsObject::from(proxy);
    store_in_refs(state, &key, BoaValue::from(obj.clone()), ctx);
    Ok(BoaValue::from(obj))
}

fn install_map_members(
    target: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
) -> Result<(), BoaError> {
    let n = node.clone();
    let get = native_fn(ctx, "get length", 0, state, move |_t, _a, _s, _c| {
        Ok(BoaValue::from(attrs_of(&n).len() as f64))
    });
    define_accessor(target, "length", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let n = node.clone();
    set_method(target, ctx, state, "item", 1, move |_t, args, state, ctx| {
        let idx = args.first().and_then(|v| v.as_number()).unwrap_or(f64::NAN);
        if !idx.is_finite() || idx < 0.0 {
            return Ok(BoaValue::null());
        }
        let attrs = attrs_of(&n);
        Ok(match attrs.get(idx as usize) {
            Some(a) => BoaValue::from(wrap_attr(state, &n, &a.name, ctx)),
            None => BoaValue::null(),
        })
    });
    let n = node.clone();
    set_method(target, ctx, state, "getNamedItem", 1, move |_t, args, state, ctx| {
        let name = arg_string(args, 0, ctx)?.to_ascii_lowercase();
        if n.borrow().get_attribute(&name).is_some() {
            Ok(BoaValue::from(wrap_attr(state, &n, &name, ctx)))
        } else {
            Ok(BoaValue::null())
        }
    });
    let n = node.clone();
    set_method(target, ctx, state, "getNamedItemNS", 2, move |_t, args, state, ctx| {
        let ns = ns_arg(args.first(), ctx)?;
        let local = arg_string(args, 1, ctx)?;
        let found = match &n.borrow().kind {
            NodeKind::Element(data) => data
                .attribute_ns(ns.as_deref(), &local)
                .map(|a| a.name.clone()),
            _ => None,
        };
        match found {
            Some(name) => Ok(BoaValue::from(wrap_attr(state, &n, &name, ctx))),
            None => Ok(BoaValue::null()),
        }
    });
    let n = node.clone();
    set_method(target, ctx, state, "setNamedItem", 1, move |_t, args, state, ctx| {
        set_named_item(state, ctx, &n, args.first())
    });
    let n = node.clone();
    set_method(target, ctx, state, "setNamedItemNS", 1, move |_t, args, state, ctx| {
        set_named_item(state, ctx, &n, args.first())
    });
    let n = node.clone();
    set_method(target, ctx, state, "removeNamedItem", 1, move |_t, args, state, ctx| {
        let name = arg_string(args, 0, ctx)?.to_ascii_lowercase();
        remove_named_item(state, ctx, &n, &name)
    });
    let n = node.clone();
    set_method(target, ctx, state, "removeNamedItemNS", 2, move |_t, args, state, ctx| {
        let ns = ns_arg(args.first(), ctx)?;
        let local = arg_string(args, 1, ctx)?;
        let found = match &n.borrow().kind {
            NodeKind::Element(data) => data
                .attribute_ns(ns.as_deref(), &local)
                .map(|a| a.name.clone()),
            _ => None,
        };
        match found {
            Some(name) => remove_named_item(state, ctx, &n, &name),
            None => Err(throw_dom_exception(
                ctx,
                "NotFoundError",
                "The attribute was not found.",
            )),
        }
    });
    Ok(())
}

pub(crate) fn set_named_item(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    element: &NodeRef,
    arg: Option<&BoaValue>,
) -> Result<BoaValue, BoaError> {
    let Some(obj) = arg.and_then(|v| v.as_object()) else {
        return Err(type_error("setNamedItem requires an Attr argument"));
    };
    let Some(data) = obj.downcast_ref::<AttrData>() else {
        return Err(type_error("setNamedItem requires an Attr argument"));
    };
    let (name, value, owner, namespace) = (data.name.clone(), attr_value(&data), attr_attached(&data), data.namespace.borrow().clone());
    drop(data);
    if let Some(owner) = &owner {
        if Rc::ptr_eq(owner, element) {
            return Ok(BoaValue::from(obj));
        }
        return Err(throw_dom_exception(
            ctx,
            "InUseAttributeError",
            "The attribute is in use by another element.",
        ));
    }
    let previous = if element.borrow().get_attribute(&name).is_some() {
        Some(wrap_attr(state, element, &name, ctx))
    } else {
        None
    };
    // Detach the previous Attr (it keeps its old value).
    if let Some(prev) = &previous {
        if let Some(prev_data) = prev.downcast_ref::<AttrData>() {
            *prev_data.detached_value.borrow_mut() =
                element.borrow().get_attribute(&name).unwrap_or_default().to_string();
            *prev_data.owner.borrow_mut() = None;
        }
    }
    set_attr_value(state, ctx, element, &name, &value);
    if namespace.is_some() {
        if let NodeKind::Element(data) = &mut element.borrow_mut().kind {
            if let Some(slot) = data.attributes.iter_mut().find(|a| a.name == name) {
                slot.namespace = namespace;
            }
        }
    }
    {
        let data = obj.downcast_ref::<AttrData>().unwrap();
        *data.owner.borrow_mut() = Some(element.clone());
    }
    // Keep the identity cache pointing at the attached Attr.
    let key = format!("__attr_{:p}_{name}", Rc::as_ptr(element));
    store_in_refs(state, &key, BoaValue::from(obj), ctx);
    Ok(match previous {
        Some(prev) => BoaValue::from(prev),
        None => BoaValue::null(),
    })
}

fn remove_named_item(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    element: &NodeRef,
    name: &str,
) -> Result<BoaValue, BoaError> {
    if element.borrow().get_attribute(name).is_none() {
        return Err(throw_dom_exception(
            ctx,
            "NotFoundError",
            "The attribute was not found.",
        ));
    }
    let attr = wrap_attr(state, element, name, ctx);
    let old = remove_attr_value(state, ctx, element, name).unwrap_or_default();
    if let Some(data) = attr.downcast_ref::<AttrData>() {
        *data.detached_value.borrow_mut() = old;
        *data.owner.borrow_mut() = None;
    }
    Ok(BoaValue::from(attr))
}

/// M246: namespace argument conversion (null/undefined/""
/// = null namespace).
pub(crate) fn ns_arg(
    arg: Option<&BoaValue>,
    ctx: &mut Context,
) -> Result<Option<String>, BoaError> {
    match arg {
        None => Ok(None),
        Some(v) if v.is_null() || v.is_undefined() => Ok(None),
        Some(v) => {
            let text = v.to_string(ctx)?.to_std_string_lossy();
            Ok(if text.is_empty() { None } else { Some(text) })
        }
    }
}

/// M246: a detached Attr (`document.createAttribute(NS)`):
/// ownerElement null until setAttributeNode/setNamedItem.
pub(crate) fn make_detached_attr(
    state: &Rc<RefCell<HostState>>,
    name: &str,
    namespace: Option<String>,
    ctx: &mut Context,
) -> JsObject {
    let proto = get_from_refs(state, "__attr_proto", ctx)
        .and_then(|v| v.as_object())
        .expect("Attr prototype not installed");
    ObjectInitializer::with_native_data_and_proto(
        AttrData {
            owner: RefCell::new(None),
            name: name.to_string(),
            namespace: RefCell::new(namespace),
            detached_value: RefCell::new(String::new()),
        },
        proto,
        ctx,
    )
    .build()
}

/// M246: (name, namespace, value, attached owner) of an Attr
/// argument, None for a non-Attr.
pub(crate) fn attr_parts(
    arg: Option<&BoaValue>,
) -> Option<(String, Option<String>, String, Option<NodeRef>)> {
    let obj = arg.and_then(|v| v.as_object())?;
    let data = obj.downcast_ref::<AttrData>()?;
    let parts = (
        data.name.clone(),
        data.namespace.borrow().clone(),
        attr_value(&data),
        attr_attached(&data),
    );
    drop(data);
    Some(parts)
}

/// M246: detach the cached Attr wrapper for (element, name)
/// after a removal through the Element NS family, keeping
/// its last value (the removeNamedItem shape).
pub(crate) fn detach_attr_wrapper(
    state: &Rc<RefCell<HostState>>,
    element: &NodeRef,
    name: &str,
    last_value: &str,
    ctx: &mut Context,
) {
    let key = format!("__attr_{:p}_{name}", Rc::as_ptr(element));
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        if let Some(data) = obj.downcast_ref::<AttrData>() {
            *data.detached_value.borrow_mut() = last_value.to_string();
            *data.owner.borrow_mut() = None;
        }
    }
}
