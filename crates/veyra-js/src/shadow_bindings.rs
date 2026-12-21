//! Shadow DOM Tier 1 (M180, chain item 23b): `attachShadow`
//! (open/closed), the `ShadowRoot` / `DocumentFragment`
//! prototypes, encapsulated subtree queries, and `<slot>`
//! assignment basics.
//!
//! Architecture: a shadow root is a real DOM node
//! (`NodeKind::ShadowRoot` in `veyra-dom`) whose `parent` stays
//! `None` — the tree is encapsulated by construction: light-DOM
//! traversal never descends into it (the root is not a child),
//! and shadow traversal never escapes (no parent link). The
//! host owns the root (`Node::shadow_root`); the root points
//! back with a `Weak`. Composed walks (event path, `getRootNode
//! ({composed:true})`, `isConnected`, `contains`) cross the
//! boundary explicitly through `veyra_dom::composed_parent`.
//!
//! Tier 1 adjudications live in the eval §6: no CSS scoping /
//! `:host` / `::slotted`, no adoptedStyleSheets, no
//! delegatesFocus behavior, no slotchange event, no shadow
//! paint composition (layout sees light DOM only), no
//! declarative shadow DOM.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::builtins::{JsArray, JsFunction};
use boa_engine::object::FunctionObjectBuilder;
use boa_engine::{js_string, Context, JsObject, JsString, JsValue as BoaValue};
use veyra_dom::{
    assigned_nodes, assigned_slot, get_element_by_id, shadow_host, valid_shadow_host, Node,
    NodeKind, NodeRef, ShadowMode,
};

use crate::bindings::{
    arg_string, define_accessor, get_from_refs, js_bool, js_str, make_native, select_descendants,
    set_method, this_is_constructed, this_node, throw_dom_exception, type_error, wrap_node,
};
use crate::collection_bindings::static_node_list;
use crate::runtime::{HostState, JsError};

/// `Element.prototype.attachShadow` + the real `shadowRoot`
/// getter (replacing the M54 always-null stub). Installed on
/// the element proto by `build_element_proto`.
pub(crate) fn install_attach_shadow(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    set_method(proto, ctx, state, "attachShadow", 1, |this, args, state, ctx| {
        let host = this_node(this)?;
        // WebIDL dictionary conversion: a missing / non-object
        // init is a TypeError before anything else.
        let Some(init) = args.first().and_then(|v| v.as_object()) else {
            return Err(type_error(
                "attachShadow: parameter 1 is not of type 'ShadowRootInit'",
            ));
        };
        let mode_value = init
            .get(JsString::from("mode"), ctx)
            .map_err(|e| e)?;
        let mode = match mode_value.as_string().map(|s| s.to_std_string_escaped()) {
            Some(m) if m == "open" => ShadowMode::Open,
            Some(m) if m == "closed" => ShadowMode::Closed,
            _ => {
                return Err(type_error(
                    "attachShadow: 'mode' is not a valid enum value of type ShadowRootMode",
                ))
            }
        };
        let tag = host.borrow().tag_name_lower().unwrap_or_default();
        if !valid_shadow_host(&tag) || host.borrow().shadow_root.is_some() {
            return Err(throw_dom_exception(
                ctx,
                "NotSupportedError",
                "attachShadow: this element does not support shadow DOM or already hosts a shadow root",
            ));
        }
        let root = Node::shadow_root(&host, mode);
        Ok(BoaValue::from(wrap_node(&root, ctx, state)))
    });

    // `Element.shadowRoot`: the root when open (identity-stable
    // through the wrapper cache), `null` when closed or absent.
    let get = crate::bindings::native_fn(ctx, "get shadowRoot", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let root = node.borrow().shadow_root.clone();
        match root {
            Some(root) if root.borrow().shadow_mode() == Some(ShadowMode::Open) => {
                Ok(BoaValue::from(wrap_node(&root, ctx, state)))
            }
            _ => Ok(BoaValue::null()),
        }
    });
    define_accessor(proto, "shadowRoot", Some(get), None, ctx)?;
    Ok(())
}

/// ParentNode query surface shared by DocumentFragment (and,
/// through the chain, ShadowRoot): querySelector(All) +
/// getElementById over the encapsulated subtree.
fn install_fragment_queries(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    set_method(proto, ctx, state, "querySelector", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let selector = arg_string(args, 0, ctx)?;
        let found = select_descendants(&node, &selector)?;
        match found.into_iter().next() {
            Some(first) => Ok(BoaValue::from(wrap_node(&first, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    set_method(proto, ctx, state, "querySelectorAll", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let selector = arg_string(args, 0, ctx)?;
        let found = select_descendants(&node, &selector)?;
        static_node_list(state, found, ctx)
    });
    set_method(proto, ctx, state, "getElementById", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let id = arg_string(args, 0, ctx)?;
        match get_element_by_id(&node, &id) {
            Some(found) => Ok(BoaValue::from(wrap_node(&found, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
}

/// `DocumentFragment.prototype` (chains to Node.prototype).
pub(crate) fn build_document_fragment_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node_proto: &JsObject,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(Some(node_proto.clone()), ());
    install_fragment_queries(&proto, ctx, state);
    crate::bindings::install_parent_node_methods(&proto, ctx, state);
    Ok(proto)
}

/// `new DocumentFragment()` — constructible in Chrome.
pub(crate) fn build_document_fragment_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    proto: &JsObject,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, |this, _args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "DocumentFragment constructor requires 'new'",
            ));
        }
        let fragment = Node::document_fragment();
        Ok(BoaValue::from(wrap_node(&fragment, ctx, state)))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("DocumentFragment")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    Ok(ctor)
}

/// `ShadowRoot.prototype` (chains to DocumentFragment.prototype):
/// `host`, `mode`, `activeElement` (Tier 1: the focused element
/// when it lives in this tree, else null), `delegatesFocus`
/// (accepted init member, behavior not implemented — reads
/// false, adjudicated), `slotAssignment` (reads "named").
pub(crate) fn build_shadow_root_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    fragment_proto: &JsObject,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(Some(fragment_proto.clone()), ());

    let get = crate::bindings::native_fn(ctx, "get host", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        match shadow_host(&node) {
            Some(host) => Ok(BoaValue::from(wrap_node(&host, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "host", Some(get), None, ctx)?;

    let get = crate::bindings::native_fn(ctx, "get mode", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let mode = node.borrow().shadow_mode();
        match mode {
            Some(ShadowMode::Open) => Ok(js_str("open")),
            Some(ShadowMode::Closed) => Ok(js_str("closed")),
            None => Ok(BoaValue::undefined()),
        }
    });
    define_accessor(&proto, "mode", Some(get), None, ctx)?;

    let get = crate::bindings::native_fn(
        ctx,
        "get activeElement",
        0,
        state,
        |this, _args, state, ctx| {
            let node = this_node(this)?;
            let active = state.borrow().shared.borrow().active_element.clone();
            match active {
                Some(active)
                    if Rc::ptr_eq(&veyra_dom::root_of(&active, false), &node) =>
                {
                    Ok(BoaValue::from(wrap_node(&active, ctx, state)))
                }
                _ => Ok(BoaValue::null()),
            }
        },
    );
    define_accessor(&proto, "activeElement", Some(get), None, ctx)?;

    let get = crate::bindings::native_fn(
        ctx,
        "get delegatesFocus",
        0,
        state,
        |_this, _args, _state, _ctx| Ok(js_bool(false)),
    );
    define_accessor(&proto, "delegatesFocus", Some(get), None, ctx)?;

    let get = crate::bindings::native_fn(
        ctx,
        "get slotAssignment",
        0,
        state,
        |_this, _args, _state, _ctx| Ok(js_str("named")),
    );
    define_accessor(&proto, "slotAssignment", Some(get), None, ctx)?;

    Ok(proto)
}

/// `HTMLSlotElement` members, installed on its per-tag proto
/// (built by the HTML_ELEMENT_TABLE loop; fetched from refs —
/// M169 rule: no captured prototype in closures, the proto is
/// only mutated here at install time).
pub(crate) fn install_slot_members(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let Some(proto) = get_from_refs(state, "__HTMLSlotElement_proto", ctx)
        .and_then(|v| v.as_object())
    else {
        return Ok(());
    };

    // `name` reflects the content attribute.
    let get = crate::bindings::native_fn(ctx, "get name", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let name = node
            .borrow()
            .get_attribute("name")
            .unwrap_or_default()
            .to_string();
        Ok(js_str(&name))
    });
    let set = crate::bindings::native_fn(ctx, "set name", 1, state, |this, args, _state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        node.borrow_mut().set_attribute("name", &value);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "name", Some(get), Some(set), ctx)?;

    set_method(&proto, ctx, state, "assignedNodes", 0, |this, args, state, ctx| {
        let node = this_node(this)?;
        let flatten = flatten_option(args, ctx);
        let nodes = assigned_nodes(&node, flatten);
        let values: Vec<BoaValue> = nodes
            .iter()
            .map(|n| BoaValue::from(wrap_node(n, ctx, state)))
            .collect();
        Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
    });
    set_method(&proto, ctx, state, "assignedElements", 0, |this, args, state, ctx| {
        let node = this_node(this)?;
        let flatten = flatten_option(args, ctx);
        let nodes: Vec<NodeRef> = assigned_nodes(&node, flatten)
            .into_iter()
            .filter(|n| matches!(n.borrow().kind, NodeKind::Element(_)))
            .collect();
        let values: Vec<BoaValue> = nodes
            .iter()
            .map(|n| BoaValue::from(wrap_node(n, ctx, state)))
            .collect();
        Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
    });
    Ok(())
}

fn flatten_option(args: &[BoaValue], ctx: &mut Context) -> bool {
    args.first()
        .and_then(|v| v.as_object())
        .and_then(|obj| obj.get(JsString::from("flatten"), ctx).ok())
        .map(|v| v.to_boolean())
        .unwrap_or(false)
}

/// `Node.prototype.assignedSlot` (spec: on Node) — the slot
/// this light child is assigned to, or null. Installed on the
/// node proto by `build_node_proto`.
pub(crate) fn install_assigned_slot(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let get = crate::bindings::native_fn(
        ctx,
        "get assignedSlot",
        0,
        state,
        |this, _args, state, ctx| {
            let node = this_node(this)?;
            match assigned_slot(&node) {
                Some(slot) => Ok(BoaValue::from(wrap_node(&slot, ctx, state))),
                None => Ok(BoaValue::null()),
            }
        },
    );
    define_accessor(proto, "assignedSlot", Some(get), None, ctx)?;
    Ok(())
}
