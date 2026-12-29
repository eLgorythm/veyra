//! M246: Document batch remainder + Element/Node remainder
//! (audit M240 queue #5/#6) + the new registry interfaces
//! (DOMImplementation, FontFaceSet, FontFace, NodeIterator
//! lives in treewalker.rs).
//!
//! Honest values only: fullscreen/pointerLock/PiP elements
//! are null (no such mode exists), exit* resolve, fonts
//! check() answers from the real system font stack,
//! execCommand implements only commands with real behavior
//! and returns false for the rest, `document.all` stays
//! ABSENT (the [[IsHTMLDDA]] exotic typeof-undefined quirk
//! cannot be done honestly on Boa — a plain object named
//! `all` would be worse than absent).

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::builtins::{JsArray, JsFunction};
use boa_engine::object::{FunctionObjectBuilder, ObjectInitializer};
use boa_engine::{js_string, Context, JsData, JsError as BoaError, JsObject, JsValue as BoaValue};
use boa_engine::symbol::JsSymbol;
use boa_gc::{custom_trace, Finalize, Trace};

use veyra_dom::node::Namespace;
use veyra_dom::{
    append_child, descendants_inclusive, insert_before, parent_node, remove_child, Node, NodeKind,
    NodeRef,
};

use crate::attr_bindings::{attr_parts, detach_attr_wrapper, make_detached_attr, ns_arg, wrap_attr};
use crate::bindings::{
    arg_node, arg_string, define_accessor, define_data, get_from_refs, js_bool, js_str,
    make_native, mark_mutated, native_fn, promise_resolve, record_dom_mutation, reject_type_error, set_method,
    store_in_refs, this_is_constructed, this_node, throw_dom_exception, type_error, wrap_node,
};
use crate::collection_bindings::{fresh_collection, CollectionFilter, CollectionKind};
use crate::observer::MutationEvent;
use crate::runtime::{HostState, JsError};

fn record_attr_change(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    target: &NodeRef,
    name: &str,
    old_value: Option<String>,
) {
    mark_mutated(state);
    record_dom_mutation(
        state,
        ctx,
        MutationEvent::Attributes {
            target: target.clone(),
            name: name.to_string(),
            old_value,
        },
    );
}

fn is_element(node: &NodeRef) -> bool {
    matches!(node.borrow().kind, NodeKind::Element(_))
}

/// The document element (`<html>`) of a document root.
fn document_element(root: &NodeRef) -> Option<NodeRef> {
    root.borrow()
        .children
        .iter()
        .find(|c| is_element(c))
        .cloned()
}

// ---------------------------------------------------------------------------
// Node remainder: hasChildNodes, lookupNamespaceURI/Prefix,
// isDefaultNamespace
// ---------------------------------------------------------------------------

/// Namespace declarations visible at `node`: walk self +
/// ancestors collecting `xmlns` / `xmlns:prefix` attributes
/// (nearest wins). Returns (prefix, uri) pairs; prefix None
/// is the default namespace.
fn namespace_declarations(node: &NodeRef) -> Vec<(Option<String>, String)> {
    let mut out: Vec<(Option<String>, String)> = Vec::new();
    let mut current = Some(node.clone());
    while let Some(candidate) = current {
        if let NodeKind::Element(data) = &candidate.borrow().kind {
            for attr in &data.attributes {
                let prefix = if attr.name == "xmlns" {
                    Some(None)
                } else {
                    attr.name
                        .strip_prefix("xmlns:")
                        .map(|p| Some(p.to_string()))
                };
                if let Some(prefix) = prefix {
                    if !out.iter().any(|(p, _)| *p == prefix) {
                        out.push((prefix, attr.value.clone()));
                    }
                }
            }
        }
        current = parent_node(&candidate);
    }
    out
}

pub(crate) fn install_node_batch(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    set_method(proto, ctx, state, "hasChildNodes", 0, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let has = !node.borrow().children.is_empty();
        Ok(js_bool(has))
    });
    set_method(
        proto,
        ctx,
        state,
        "lookupNamespaceURI",
        1,
        |this, args, _state, ctx| {
            let node = this_node(this)?;
            let prefix = match args.first() {
                None => None,
                Some(v) if v.is_null() || v.is_undefined() => None,
                Some(_) => {
                    let text = arg_string(args, 0, ctx)?;
                    if text.is_empty() { None } else { Some(text) }
                }
            };
            // Spec special cases.
            match prefix.as_deref() {
                Some("xml") => return Ok(js_str("http://www.w3.org/XML/1998/namespace")),
                Some("xmlns") => {
                    return Ok(js_str("http://www.w3.org/2000/xmlns/"));
                }
                _ => {}
            }
            // The element's own namespace answers its prefix
            // (createElementNS case, no xmlns attribute).
            if let NodeKind::Element(data) = &node.borrow().kind {
                let own_prefix = data.tag.split_once(':').map(|(p, _)| p.to_string());
                if own_prefix == prefix {
                    if let Some(ns) = node.borrow().namespace() {
                        return Ok(js_str(&ns.uri()));
                    }
                }
            }
            for (declared, uri) in namespace_declarations(&node) {
                if declared == prefix {
                    return Ok(if uri.is_empty() {
                        BoaValue::null()
                    } else {
                        js_str(&uri)
                    });
                }
            }
            Ok(BoaValue::null())
        },
    );
    set_method(proto, ctx, state, "lookupPrefix", 1, |this, args, _state, ctx| {
        let node = this_node(this)?;
        let namespace = ns_arg(args.first(), ctx)?;
        let Some(namespace) = namespace else {
            return Ok(BoaValue::null());
        };
        if namespace == "http://www.w3.org/XML/1998/namespace" {
            return Ok(js_str("xml"));
        }
        if namespace == "http://www.w3.org/2000/xmlns/" {
            return Ok(js_str("xmlns"));
        }
        if let NodeKind::Element(data) = &node.borrow().kind {
            if node.borrow().namespace().map(|n| n.uri()).as_deref()
                == Some(namespace.as_str())
            {
                if let Some((prefix, _)) = data.tag.split_once(':') {
                    return Ok(js_str(prefix));
                }
            }
        }
        for (prefix, uri) in namespace_declarations(&node) {
            if uri == namespace {
                if let Some(prefix) = prefix {
                    return Ok(js_str(&prefix));
                }
            }
        }
        Ok(BoaValue::null())
    });
    set_method(
        proto,
        ctx,
        state,
        "isDefaultNamespace",
        1,
        |this, args, _state, ctx| {
            let node = this_node(this)?;
            let namespace = ns_arg(args.first(), ctx)?;
            let default = namespace_declarations(&node)
                .into_iter()
                .find(|(p, _)| p.is_none())
                .map(|(_, uri)| uri)
                .filter(|uri| !uri.is_empty())
                .or_else(|| {
                    // No declaration: the element's own
                    // namespace is the default when it has no
                    // prefix (HTML documents).
                    if let NodeKind::Element(data) = &node.borrow().kind {
                        if !data.tag.contains(':') {
                            return node.borrow().namespace().map(|n| n.uri());
                        }
                    }
                    None
                });
            Ok(js_bool(default == namespace))
        },
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Element remainder
// ---------------------------------------------------------------------------

pub(crate) fn install_element_batch(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    set_method(proto, ctx, state, "hasAttributes", 0, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let has = match &node.borrow().kind {
            NodeKind::Element(data) => !data.attributes.is_empty(),
            _ => false,
        };
        Ok(js_bool(has))
    });

    // Attribute-node family.
    set_method(proto, ctx, state, "getAttributeNode", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let name = arg_string(args, 0, ctx)?;
        let found = match &node.borrow().kind {
            NodeKind::Element(data) => data
                .attributes
                .iter()
                .find(|a| a.name == name.to_ascii_lowercase() || a.name == name)
                .map(|a| a.name.clone()),
            _ => None,
        };
        match found {
            Some(name) => Ok(BoaValue::from(wrap_attr(state, &node, &name, ctx))),
            None => Ok(BoaValue::null()),
        }
    });
    set_method(proto, ctx, state, "getAttributeNodeNS", 2, |this, args, state, ctx| {
        let node = this_node(this)?;
        let namespace = ns_arg(args.first(), ctx)?;
        let local = arg_string(args, 1, ctx)?;
        let found = match &node.borrow().kind {
            NodeKind::Element(data) => data
                .attribute_ns(namespace.as_deref(), &local)
                .map(|a| a.name.clone()),
            _ => None,
        };
        match found {
            Some(name) => Ok(BoaValue::from(wrap_attr(state, &node, &name, ctx))),
            None => Ok(BoaValue::null()),
        }
    });
    for name in ["setAttributeNode", "setAttributeNodeNS"] {
        set_method(proto, ctx, state, name, 1, |this, args, state, ctx| {
            let node = this_node(this)?;
            if attr_parts(args.first()).is_none() {
                return Err(type_error(
                    "setAttributeNode: argument is not an Attr",
                ));
            }
            crate::attr_bindings::set_named_item(state, ctx, &node, args.first())
        });
    }
    set_method(proto, ctx, state, "removeAttributeNode", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let Some((name, _ns, _value, owner)) = attr_parts(args.first()) else {
            return Err(type_error("removeAttributeNode: argument is not an Attr"));
        };
        if !owner.as_ref().is_some_and(|o| Rc::ptr_eq(o, &node)) {
            return Err(throw_dom_exception(
                ctx,
                "NotFoundError",
                "removeAttributeNode: the attribute is not an attribute of this element",
            ));
        }
        let old = node.borrow().get_attribute(&name).map(str::to_string);
        node.borrow_mut().remove_attribute(&name);
        detach_attr_wrapper(state, &node, &name, old.as_deref().unwrap_or(""), ctx);
        record_attr_change(state, ctx, &node, &name, old);
        Ok(args.first().cloned().unwrap_or(BoaValue::null()))
    });

    // NS attribute family.
    set_method(proto, ctx, state, "getAttributeNS", 2, |this, args, _state, ctx| {
        let node = this_node(this)?;
        let namespace = ns_arg(args.first(), ctx)?;
        let local = arg_string(args, 1, ctx)?;
        let value = match &node.borrow().kind {
            NodeKind::Element(data) => data
                .attribute_ns(namespace.as_deref(), &local)
                .map(|a| a.value.clone()),
            _ => None,
        };
        match value {
            Some(value) => Ok(js_str(&value)),
            None => Ok(BoaValue::null()),
        }
    });
    set_method(proto, ctx, state, "hasAttributeNS", 2, |this, args, _state, ctx| {
        let node = this_node(this)?;
        let namespace = ns_arg(args.first(), ctx)?;
        let local = arg_string(args, 1, ctx)?;
        let has = match &node.borrow().kind {
            NodeKind::Element(data) => {
                data.attribute_ns(namespace.as_deref(), &local).is_some()
            }
            _ => false,
        };
        Ok(js_bool(has))
    });
    set_method(proto, ctx, state, "setAttributeNS", 3, |this, args, state, ctx| {
        let node = this_node(this)?;
        let namespace = ns_arg(args.first(), ctx)?;
        let qualified = arg_string(args, 1, ctx)?;
        let value = arg_string(args, 2, ctx)?;
        veyra_dom::names::validate_qualified_name(&qualified, namespace.as_deref())
            .map_err(|name| {
                throw_dom_exception(
                    ctx,
                    name,
                    &format!("setAttributeNS: invalid qualified name {qualified:?}"),
                )
            })?;
        let local = qualified
            .split_once(':')
            .map(|(_, l)| l.to_string())
            .unwrap_or_else(|| qualified.clone());
        let old = match &node.borrow().kind {
            NodeKind::Element(data) => data
                .attribute_ns(namespace.as_deref(), &local)
                .map(|a| a.value.clone()),
            _ => None,
        };
        node.borrow_mut()
            .set_attribute_ns(namespace.as_deref(), &qualified, &value);
        if old.as_deref() != Some(value.as_str()) {
            record_attr_change(state, ctx, &node, &qualified, old);
        } else {
            mark_mutated(state);
        }
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "removeAttributeNS", 2, |this, args, state, ctx| {
        let node = this_node(this)?;
        let namespace = ns_arg(args.first(), ctx)?;
        let local = arg_string(args, 1, ctx)?;
        let existing = match &node.borrow().kind {
            NodeKind::Element(data) => data
                .attribute_ns(namespace.as_deref(), &local)
                .map(|a| (a.name.clone(), a.value.clone())),
            _ => None,
        };
        if let Some((name, old)) = existing {
            if let NodeKind::Element(data) = &mut node.borrow_mut().kind {
                data.remove_attribute_ns(namespace.as_deref(), &local);
            }
            detach_attr_wrapper(state, &node, &name, &old, ctx);
            record_attr_change(state, ctx, &node, &name, Some(old));
        }
        Ok(BoaValue::undefined())
    });
    set_method(
        proto,
        ctx,
        state,
        "getElementsByTagNameNS",
        2,
        |this, args, state, ctx| {
            let node = this_node(this)?;
            let namespace = match args.first() {
                Some(v) if !v.is_null() && !v.is_undefined() => {
                    let text = arg_string(args, 0, ctx)?;
                    if text == "*" {
                        Some("*".to_string())
                    } else if text.is_empty() {
                        None
                    } else {
                        Some(text)
                    }
                }
                _ => None,
            };
            let local = arg_string(args, 1, ctx)?;
            fresh_collection(
                state,
                &node,
                CollectionFilter::ByTagNameNS(namespace, local),
                CollectionKind::HtmlCollection,
                true,
                ctx,
            )
        },
    );

    // outerText: getter = innerText (rendered text); setter
    // replaces the node with text/<br> sequence per spec.
    let get = native_fn(ctx, "get outerText", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        let hook = state.borrow().shared.borrow().style_hook.clone();
        let Some(hook) = hook else {
            return Err(type_error(
                "outerText requires a layout engine (no style hook installed)",
            ));
        };
        Ok(js_str(&crate::inner_text::inner_text(&node, &*hook)))
    });
    let set = native_fn(ctx, "set outerText", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = match args.first() {
            None => String::new(),
            Some(v) if v.is_null() || v.is_undefined() => String::new(),
            Some(_) => arg_string(args, 0, ctx)?,
        };
        let Some(parent) = parent_node(&node) else {
            return Ok(BoaValue::undefined());
        };
        if matches!(parent.borrow().kind, NodeKind::Document) {
            return Err(throw_dom_exception(
                ctx,
                "NoModificationAllowedError",
                "outerText: parent is a Document",
            ));
        }
        let mut replacement: Vec<NodeRef> = Vec::new();
        for (i, part) in value.split('\n').enumerate() {
            if i > 0 {
                replacement.push(Node::element("br"));
            }
            if !part.is_empty() {
                replacement.push(Node::text(part));
            }
        }
        for child in &replacement {
            insert_before(&parent, child.clone(), Some(&node))
                .map_err(|e| type_error(e.to_string()))?;
        }
        let _ = remove_child(&parent, &node);
        mark_mutated(state);
        record_dom_mutation(
            state,
            ctx,
            MutationEvent::ChildList {
                target: parent,
                added: replacement,
                removed: vec![node],
                previous_sibling: None,
                next_sibling: None,
            },
        );
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "outerText", Some(get), Some(set), ctx)?;

    // slot / part / popover reflection.
    let get = native_fn(ctx, "get slot", 0, state, |this, _args, _s, _c| {
        let node = this_node(this)?;
        let value = node.borrow().get_attribute("slot").unwrap_or("").to_string();
        Ok(js_str(&value))
    });
    let set = native_fn(ctx, "set slot", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        node.borrow_mut().set_attribute("slot", &value);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "slot", Some(get), Some(set), ctx)?;
    let get = native_fn(ctx, "get part", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        crate::class_list_bindings::element_token_list(state, &node, ctx, "part")
    });
    define_accessor(proto, "part", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get popover", 0, state, |this, _args, _s, _c| {
        let node = this_node(this)?;
        let attr = node.borrow().get_attribute("popover").map(str::to_string);
        Ok(match attr.as_deref() {
            None => BoaValue::null(),
            Some(value) => {
                let lower = value.to_ascii_lowercase();
                js_str(match lower.as_str() {
                    "" | "auto" => "auto",
                    "manual" => "manual",
                    "hint" => "hint",
                    _ => "manual",
                })
            }
        })
    });
    let set = native_fn(ctx, "set popover", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        match args.first() {
            Some(v) if v.is_null() => {
                if node.borrow().popover_open {
                    popover_hide(&node, state, ctx);
                }
                node.borrow_mut().remove_attribute("popover");
            }
            _ => {
                let value = arg_string(args, 0, ctx)?;
                node.borrow_mut().set_attribute("popover", &value);
            }
        }
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "popover", Some(get), Some(set), ctx)?;

    // Popover show/hide/toggle (M246 state/events; M262 top
    // layer, exclusivity, light-dismiss, invoker).
    set_method(proto, ctx, state, "showPopover", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        popover_set_showing(&node, true, state, ctx)?;
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "hidePopover", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        popover_set_showing(&node, false, state, ctx)?;
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "togglePopover", 0, |this, args, state, ctx| {
        let node = this_node(this)?;
        let showing = node.borrow().popover_open;
        let force = args.first().and_then(|v| {
            if v.is_undefined() {
                None
            } else if v.is_object() {
                v.as_object()
                    .and_then(|o| o.get(js_string!("force"), ctx).ok())
                    .filter(|f| !f.is_undefined())
                    .map(|f| f.to_boolean())
            } else {
                Some(v.to_boolean())
            }
        });
        let target = force.unwrap_or(!showing);
        if target != showing {
            popover_set_showing(&node, target, state, ctx)?;
        }
        Ok(js_bool(target))
    });
    // M263 fullscreen (headless-honest: fills viewport).
    set_method(proto, ctx, state, "requestFullscreen", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        fullscreen_request(&node, state, ctx)
    });
    Ok(())
}


/// M263: topmost fullscreen element (stack by top seq).
pub(crate) fn topmost_fullscreen(state: &Rc<RefCell<HostState>>) -> Option<NodeRef> {
    let root = state.borrow().shared.borrow().document_root.clone();
    descendants_inclusive(&root)
        .into_iter()
        .filter(|n| n.borrow().fullscreen)
        .max_by_key(|n| n.borrow().fullscreen_top_seq)
}

fn queue_fs_event(state: &Rc<RefCell<HostState>>, node: &NodeRef, name: &'static str) {
    state.borrow_mut().pending_fullscreen_events.push((node.clone(), name));
}

/// M263 exit: pop the topmost fullscreen element, queue
/// fullscreenchange. Returns the exited element.
pub(crate) fn fullscreen_exit(state: &Rc<RefCell<HostState>>) -> Option<NodeRef> {
    let top = topmost_fullscreen(state)?;
    {
        let mut b = top.borrow_mut();
        b.fullscreen = false;
        b.fullscreen_top_seq = 0;
    }
    mark_mutated(state);
    queue_fs_event(state, &top, "fullscreenchange");
    Some(top)
}

fn fullscreen_request(
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    // Connected check: ancestor chain reaches document root.
    let root = state.borrow().shared.borrow().document_root.clone();
    let mut cur = Some(node.clone());
    let mut connected = false;
    while let Some(n) = cur {
        if Rc::ptr_eq(&n, &root) { connected = true; break; }
        cur = parent_node(&n);
    }
    if !connected {
        queue_fs_event(state, node, "fullscreenerror");
        return reject_type_error(ctx, "requestFullscreen: element is not connected");
    }
    if node.borrow().fullscreen {
        return promise_resolve(ctx, BoaValue::undefined());
    }
    // Hide auto/hint popovers outside the fullscreen element
    // (hide-popovers-until, flat rule).
    for pop in open_popovers(state) {
        if popover_kind(&pop) != Some("manual")
            && !crate::dialog_bindings::is_within(&pop, node)
        {
            popover_hide(&pop, state, ctx);
        }
    }
    let seq = descendants_inclusive(&root).iter().map(|n| {
        let b = n.borrow();
        b.dialog_top_seq.max(b.popover_top_seq).max(b.fullscreen_top_seq)
    }).max().unwrap_or(0) + 1;
    {
        let mut b = node.borrow_mut();
        b.fullscreen = true;
        b.fullscreen_top_seq = seq;
    }
    mark_mutated(state);
    queue_fs_event(state, node, "fullscreenchange");
    promise_resolve(ctx, BoaValue::undefined())
}

/// M262: normalized popover kind, None without the attribute.
/// Unknown values are manual (spec enumerated reflection).
pub(crate) fn popover_kind(node: &NodeRef) -> Option<&'static str> {
    let attr = node.borrow().get_attribute("popover")?.to_ascii_lowercase();
    Some(match attr.as_str() {
        "" | "auto" => "auto",
        "hint" => "hint",
        _ => "manual",
    })
}

fn open_popovers(state: &Rc<RefCell<HostState>>) -> Vec<NodeRef> {
    let root = state.borrow().shared.borrow().document_root.clone();
    descendants_inclusive(&root)
        .into_iter()
        .filter(|n| n.borrow().popover_open)
        .collect()
}

/// Topmost open popover by shared top-layer sequence (Esc).
pub(crate) fn topmost_popover(state: &Rc<RefCell<HostState>>) -> Option<NodeRef> {
    open_popovers(state)
        .into_iter()
        .max_by_key(|n| n.borrow().popover_top_seq)
}

/// Hide without InvalidStateError (exclusivity/light-dismiss/
/// Esc/attr-removal paths). beforetoggle is not cancelable on
/// hide; toggle is queued as a task (spec).
pub(crate) fn popover_hide(
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) {
    if !node.borrow().popover_open {
        return;
    }
    dispatch_toggle_event(node, "beforetoggle", "open", "closed", state, ctx);
    {
        let mut b = node.borrow_mut();
        b.popover_open = false;
        b.popover_top_seq = 0;
    }
    mark_mutated(state);
    state
        .borrow_mut()
        .pending_popover_toggle
        .push((node.clone(), "open", "closed"));
}

/// M262 light-dismiss: a trusted press outside an open
/// auto/hint popover (and outside its invoker) closes it.
/// Manual popovers never light-dismiss. Nested-popover
/// ancestor exceptions are a recorded remainder (flat rule).
pub(crate) fn popover_light_dismiss(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    target: &NodeRef,
) {
    for pop in open_popovers(state) {
        let kind = popover_kind(&pop).unwrap_or("manual");
        if kind == "manual" {
            continue;
        }
        if crate::dialog_bindings::is_within(target, &pop) {
            continue;
        }
        // The invoker toggles on click; its press must not
        // dismiss first (would reopen on the click).
        let pop_id = pop.borrow().get_attribute("id").map(str::to_string);
        let is_invoker = pop_id.is_some_and(|id| {
            let mut cur = Some(target.clone());
            let mut found = false;
            while let Some(n) = cur {
                if n.borrow().get_attribute("popovertarget") == Some(id.as_str()) {
                    found = true;
                    break;
                }
                cur = parent_node(&n);
            }
            found
        });
        if !is_invoker {
            popover_hide(&pop, state, ctx);
        }
    }
}

fn popover_set_showing(
    node: &NodeRef,
    showing: bool,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<(), BoaError> {
    let Some(kind) = popover_kind(node) else {
        return Err(throw_dom_exception(
            ctx,
            "InvalidStateError",
            "popover: element has no popover attribute",
        ));
    };
    let currently = node.borrow().popover_open;
    if currently == showing {
        return Err(throw_dom_exception(
            ctx,
            "InvalidStateError",
            if showing {
                "showPopover: popover is already showing"
            } else {
                "hidePopover: popover is not showing"
            },
        ));
    }
    if !showing {
        popover_hide(node, state, ctx);
        return Ok(());
    }
    // beforetoggle, cancelable on show only.
    let proceed = dispatch_toggle_event(node, "beforetoggle", "closed", "open", state, ctx);
    if !proceed {
        return Ok(());
    }
    // Auto exclusivity: showing auto closes other auto+hint;
    // showing hint closes other hint; manual closes nothing.
    // (Nested ancestor exceptions: recorded remainder.)
    if kind != "manual" {
        for other in open_popovers(state) {
            if Rc::ptr_eq(&other, node) {
                continue;
            }
            let other_kind = popover_kind(&other).unwrap_or("manual");
            let close = match kind {
                "auto" => other_kind != "manual",
                _ => other_kind == "hint",
            };
            if close {
                popover_hide(&other, state, ctx);
            }
        }
    }
    let root = state.borrow().shared.borrow().document_root.clone();
    let seq = descendants_inclusive(&root)
        .iter()
        .map(|n| {
            let b = n.borrow();
            b.dialog_top_seq.max(b.popover_top_seq)
        })
        .max()
        .unwrap_or(0)
        + 1;
    {
        let mut b = node.borrow_mut();
        b.popover_open = true;
        b.popover_top_seq = seq;
    }
    mark_mutated(state);
    state
        .borrow_mut()
        .pending_popover_toggle
        .push((node.clone(), "closed", "open"));
    Ok(())
}

/// M262 invoker activation (`popovertarget`): toggle/show/
/// hide the referenced popover. Returns true when handled.
pub(crate) fn popover_invoker_activate(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    invoker: &NodeRef,
) -> bool {
    let Some(id) = invoker.borrow().get_attribute("popovertarget").map(str::to_string) else {
        return false;
    };
    if id.is_empty() {
        return false;
    }
    let root = state.borrow().shared.borrow().document_root.clone();
    let Some(target) = descendants_inclusive(&root)
        .into_iter()
        .find(|n| n.borrow().get_attribute("id") == Some(id.as_str()))
    else {
        return false;
    };
    if popover_kind(&target).is_none() {
        return false;
    }
    let action = invoker
        .borrow()
        .get_attribute("popovertargetaction")
        .unwrap_or("toggle")
        .to_ascii_lowercase();
    let showing = target.borrow().popover_open;
    let want = match action.as_str() {
        "show" => true,
        "hide" => false,
        _ => !showing,
    };
    if want != showing {
        let _ = popover_set_showing(&target, want, state, ctx);
    }
    true
}

/// Dispatch a ToggleEvent-shaped event; returns false when a
/// cancelable event was prevented. ToggleEvent constructor
/// exists (M235); build through the global so instanceof and
/// oldState/newState are the real interface's.
pub(crate) fn dispatch_toggle_event(
    node: &NodeRef,
    event_type: &str,
    old_state: &str,
    new_state: &str,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> bool {
    let global = ctx.global_object();
    let Ok(ctor) = global.get(js_string!("ToggleEvent"), ctx) else {
        return true;
    };
    let Some(ctor_fn) = ctor.as_object().and_then(JsFunction::from_object) else {
        return true;
    };
    let init = ObjectInitializer::new(ctx)
        .property(js_string!("oldState"), js_str(old_state), boa_engine::property::Attribute::all())
        .property(js_string!("newState"), js_str(new_state), boa_engine::property::Attribute::all())
        .property(
            js_string!("cancelable"),
            BoaValue::from(event_type == "beforetoggle" && new_state == "open"),
            boa_engine::property::Attribute::all(),
        )
        .build();
    let Ok(event) = ctor_fn.construct(&[js_str(event_type), BoaValue::from(init)], None, ctx)
    else {
        return true;
    };
    let target = wrap_node(node, ctx, state);
    let Ok(dispatch) = target.get(js_string!("dispatchEvent"), ctx) else {
        return true;
    };
    let Some(dispatch_fn) = dispatch.as_object().and_then(JsFunction::from_object) else {
        return true;
    };
    match dispatch_fn.call(&BoaValue::from(target), &[BoaValue::from(event)], ctx) {
        Ok(value) => value.to_boolean(),
        Err(_) => true,
    }
}

// ---------------------------------------------------------------------------
// Document remainder
// ---------------------------------------------------------------------------

fn format_last_modified(epoch_ms: f64) -> String {
    // MM/DD/YYYY HH:MM:SS (UTC; the VM clock — recorded
    // remainder: no per-document HTTP Last-Modified is
    // tracked, so this is the document load instant, the
    // spec fallback form).
    let secs = (epoch_ms / 1000.0).floor() as i64;
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{:02}/{:02}/{:04} {:02}:{:02}:{:02}",
        m,
        d,
        y,
        tod / 3600,
        (tod % 3600) / 60,
        tod % 60
    )
}

pub(crate) fn install_document_batch(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // domain: registrable-domain getter; setter accepts a
    // same-site suffix (recorded, origin unchanged — the
    // engine has no document.domain origin relaxation) and
    // throws SecurityError otherwise, per spec shape.
    let get = native_fn(ctx, "get domain", 0, state, |this, _args, state, _ctx| {
        let root = this_node(this)?;
        let url = crate::frame_bindings::document_url_for(state, &root);
        let host = veyra_core::parse_url(&url)
            .map(|u| u.host)
            .unwrap_or_default();
        Ok(js_str(&host))
    });
    let set = native_fn(ctx, "set domain", 1, state, |this, args, state, ctx| {
        let root = this_node(this)?;
        let value = arg_string(args, 0, ctx)?.to_ascii_lowercase();
        let url = crate::frame_bindings::document_url_for(state, &root);
        let host = veyra_core::parse_url(&url)
            .map(|u| u.host.to_ascii_lowercase())
            .unwrap_or_default();
        let ok = !host.is_empty()
            && (value == host
                || (host.ends_with(&value)
                    && host.as_bytes()[host.len() - value.len() - 1] == b'.'));
        if !ok {
            return Err(throw_dom_exception(
                ctx,
                "SecurityError",
                "document.domain: not a registrable-domain suffix of the host",
            ));
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "domain", Some(get), Some(set), ctx)?;

    let get = native_fn(ctx, "get lastModified", 0, state, |this, _args, state, _ctx| {
        let _root = this_node(this)?;
        let epoch_ms = state.borrow().shared.borrow().time_origin_epoch_ms;
        Ok(js_str(&format_last_modified(epoch_ms)))
    });
    define_accessor(proto, "lastModified", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get currentScript", 0, state, |this, _args, state, ctx| {
        let _root = this_node(this)?;
        let current = state.borrow().shared.borrow().current_script.clone();
        match current {
            Some(node) => Ok(BoaValue::from(wrap_node(&node, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(proto, "currentScript", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get designMode", 0, state, |this, _args, state, _ctx| {
        let _root = this_node(this)?;
        Ok(js_str(if state.borrow().shared.borrow().design_mode {
            "on"
        } else {
            "off"
        }))
    });
    let set = native_fn(ctx, "set designMode", 1, state, |this, args, state, ctx| {
        let _root = this_node(this)?;
        let value = arg_string(args, 0, ctx)?.to_ascii_lowercase();
        if value == "on" || value == "off" {
            state.borrow().shared.borrow_mut().design_mode = value == "on";
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "designMode", Some(get), Some(set), ctx)?;

    // dir reflection on the document element.
    let get = native_fn(ctx, "get dir", 0, state, |this, _args, _s, _c| {
        let root = this_node(this)?;
        let value = document_element(&root)
            .and_then(|el| el.borrow().get_attribute("dir").map(str::to_string))
            .unwrap_or_default()
            .to_ascii_lowercase();
        Ok(js_str(match value.as_str() {
            "ltr" => "ltr",
            "rtl" => "rtl",
            "auto" => "auto",
            _ => "",
        }))
    });
    let set = native_fn(ctx, "set dir", 1, state, |this, args, state, ctx| {
        let root = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        if let Some(el) = document_element(&root) {
            el.borrow_mut().set_attribute("dir", &value);
            mark_mutated(state);
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "dir", Some(get), Some(set), ctx)?;

    // implementation / fonts: [SameObject] per realm.
    let get = native_fn(ctx, "get implementation", 0, state, |this, _args, state, ctx| {
        let _root = this_node(this)?;
        Ok(BoaValue::from(dom_implementation_instance(state, ctx)?))
    });
    define_accessor(proto, "implementation", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get fonts", 0, state, |this, _args, state, ctx| {
        let _root = this_node(this)?;
        Ok(BoaValue::from(font_face_set_instance(state, ctx)?))
    });
    define_accessor(proto, "fonts", Some(get), None, ctx)?;

    // M263 fullscreen element/enabled/exit; pointer lock /
    // PiP stay null honest.
    let get = native_fn(ctx, "get fullscreenElement", 0, state, |this, _a, state, ctx| {
        let _root = this_node(this)?;
        match topmost_fullscreen(state) {
            Some(el) => Ok(BoaValue::from(wrap_node(&el, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(proto, "fullscreenElement", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get fullscreenEnabled", 0, state, |this, _a, _s, _c| {
        let _root = this_node(this)?;
        Ok(js_bool(true))
    });
    define_accessor(proto, "fullscreenEnabled", Some(get), None, ctx)?;
    set_method(proto, ctx, state, "exitFullscreen", 0, |this, _args, state, ctx| {
        let _root = this_node(this)?;
        fullscreen_exit(state);
        promise_resolve(ctx, BoaValue::undefined())
    });
    for name in ["pointerLockElement", "pictureInPictureElement"] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, |this, _a, _s, _c| {
            let _root = this_node(this)?;
            Ok(BoaValue::null())
        });
        define_accessor(proto, name, Some(get), None, ctx)?;
    }
    for name in ["exitPointerLock", "exitPictureInPicture"] {
        set_method(proto, ctx, state, name, 0, |this, _args, _state, ctx| {
            let _root = this_node(this)?;
            promise_resolve(ctx, BoaValue::undefined())
        });
    }

    set_method(proto, ctx, state, "getElementsByName", 1, |this, args, state, ctx| {
        let root = this_node(this)?;
        let name = arg_string(args, 0, ctx)?;
        fresh_collection(
            state,
            &root,
            CollectionFilter::ByName(name),
            CollectionKind::NodeList,
            true,
            ctx,
        )
    });
    set_method(
        proto,
        ctx,
        state,
        "getElementsByTagNameNS",
        2,
        |this, args, state, ctx| {
            let root = this_node(this)?;
            let namespace = match args.first() {
                Some(v) if !v.is_null() && !v.is_undefined() => {
                    let text = arg_string(args, 0, ctx)?;
                    if text == "*" {
                        Some("*".to_string())
                    } else if text.is_empty() {
                        None
                    } else {
                        Some(text)
                    }
                }
                _ => None,
            };
            let local = arg_string(args, 1, ctx)?;
            fresh_collection(
                state,
                &root,
                CollectionFilter::ByTagNameNS(namespace, local),
                CollectionKind::HtmlCollection,
                true,
                ctx,
            )
        },
    );

    set_method(proto, ctx, state, "createEvent", 1, |this, args, _state, ctx| {
        let _root = this_node(this)?;
        let name = arg_string(args, 0, ctx)?;
        let interface = match name.to_ascii_lowercase().as_str() {
            "event" | "events" | "htmlevents" | "svgevents" => "Event",
            "customevent" => "CustomEvent",
            "mouseevent" | "mouseevents" => "MouseEvent",
            "keyboardevent" => "KeyboardEvent",
            "uievent" | "uievents" => "UIEvent",
            "focusevent" => "FocusEvent",
            "compositionevent" => "CompositionEvent",
            "wheelevent" => "WheelEvent",
            "inputevent" => "InputEvent",
            "pointerevent" => "PointerEvent",
            "touchevent" => "TouchEvent",
            "dragevent" => "DragEvent",
            "clipboardevent" => "ClipboardEvent",
            "hashchangeevent" => "HashChangeEvent",
            "popstateevent" => "PopStateEvent",
            "storageevent" => "StorageEvent",
            "messageevent" => "MessageEvent",
            "errorevent" => "ErrorEvent",
            "progressevent" => "ProgressEvent",
            "animationevent" => "AnimationEvent",
            "transitionevent" => "TransitionEvent",
            "beforeunloadevent" => "BeforeUnloadEvent",
            "submitevent" => "SubmitEvent",
            "formdataevent" => "FormDataEvent",
            "toggleevent" => "ToggleEvent",
            _ => {
                return Err(throw_dom_exception(
                    ctx,
                    "NotSupportedError",
                    &format!("createEvent: '{name}' is not a supported event interface"),
                ));
            }
        };
        let global = ctx.global_object();
        let ctor = global
            .get(js_string!(interface), ctx)
            .ok()
            .and_then(|v| v.as_object())
            .and_then(JsFunction::from_object)
            .ok_or_else(|| type_error(format!("{interface} constructor missing")))?;
        let event = ctor.construct(&[js_str("")], None, ctx)?;
        Ok(BoaValue::from(event))
    });

    set_method(
        proto,
        ctx,
        state,
        "createNodeIterator",
        1,
        |this, args, state, ctx| crate::treewalker::create_node_iterator(this, args, state, ctx),
    );

    set_method(proto, ctx, state, "createAttribute", 1, |this, args, state, ctx| {
        let root = this_node(this)?;
        let name = arg_string(args, 0, ctx)?;
        // HTML document: name lowercased; invalid chars throw.
        let name = if root.borrow().html_document {
            name.to_ascii_lowercase()
        } else {
            name
        };
        veyra_dom::names::validate_qualified_name(&name, None).map_err(|err_name| {
            throw_dom_exception(
                ctx,
                err_name,
                &format!("createAttribute: invalid name {name:?}"),
            )
        })?;
        Ok(BoaValue::from(make_detached_attr(state, &name, None, ctx)))
    });
    set_method(proto, ctx, state, "createAttributeNS", 2, |this, args, state, ctx| {
        let _root = this_node(this)?;
        let namespace = ns_arg(args.first(), ctx)?;
        let qualified = arg_string(args, 1, ctx)?;
        veyra_dom::names::validate_qualified_name(&qualified, namespace.as_deref())
            .map_err(|err_name| {
                throw_dom_exception(
                    ctx,
                    err_name,
                    &format!("createAttributeNS: invalid qualified name {qualified:?}"),
                )
            })?;
        Ok(BoaValue::from(make_detached_attr(
            state,
            &qualified,
            namespace,
            ctx,
        )))
    });

    // caretRangeFromPoint: real hit test, collapsed range at
    // the hit element's start (no text-position mapping in
    // the layout hook — recorded remainder).
    set_method(
        proto,
        ctx,
        state,
        "caretRangeFromPoint",
        2,
        |this, args, state, ctx| {
            let root = this_node(this)?;
            let x = args.first().map(|v| v.to_number(ctx)).transpose()?.unwrap_or(0.0);
            let y = args.get(1).map(|v| v.to_number(ctx)).transpose()?.unwrap_or(0.0);
            let hook = state.borrow().shared.borrow().hit_test_hook.clone();
            let Some(hook) = hook else {
                return Ok(BoaValue::null());
            };
            let hits = hook(x, y);
            let Some(hit) = hits.into_iter().find(|n| is_element(n)) else {
                return Ok(BoaValue::null());
            };
            let range = crate::range::new_range(&root, ctx, state)?;
            let set_start = range
                .get(js_string!("setStart"), ctx)
                .ok()
                .and_then(|v| v.as_object())
                .and_then(JsFunction::from_object);
            if let Some(set_start) = set_start {
                let target = wrap_node(&hit, ctx, state);
                let _ = set_start.call(
                    &BoaValue::from(range.clone()),
                    &[BoaValue::from(target), BoaValue::from(0.0)],
                    ctx,
                );
            }
            Ok(BoaValue::from(range))
        },
    );

    // M248: caretPositionFromPoint — same hit test as
    // caretRangeFromPoint, CaretPosition shape (offsetNode =
    // hit element, offset 0; no text-position mapping in the
    // layout hook — same recorded remainder).
    set_method(
        proto,
        ctx,
        state,
        "caretPositionFromPoint",
        2,
        |this, args, state, ctx| {
            let _root = this_node(this)?;
            let x = args.first().map(|v| v.to_number(ctx)).transpose()?.unwrap_or(0.0);
            let y = args.get(1).map(|v| v.to_number(ctx)).transpose()?.unwrap_or(0.0);
            let hook = state.borrow().shared.borrow().hit_test_hook.clone();
            let Some(hook) = hook else {
                return Ok(BoaValue::null());
            };
            let hits = hook(x, y);
            let Some(hit) = hits.into_iter().find(|n| is_element(n)) else {
                return Ok(BoaValue::null());
            };
            let proto = get_from_refs(state, "__caret_position_proto", ctx)
                .and_then(|v| v.as_object())
                .ok_or_else(|| type_error("CaretPosition prototype not installed"))?;
            let obj = JsObject::from_proto_and_data(Some(proto), ());
            let _ = define_data(
                &obj,
                "offsetNode",
                BoaValue::from(wrap_node(&hit, ctx, state)),
                true,
                true,
                true,
                ctx,
            );
            let _ = define_data(&obj, "offset", BoaValue::from(0.0), true, true, true, ctx);
            let _ = define_data(&obj, "__x", BoaValue::from(x), true, false, true, ctx);
            let _ = define_data(&obj, "__y", BoaValue::from(y), true, false, true, ctx);
            Ok(BoaValue::from(obj))
        },
    );

    install_exec_command(proto, ctx, state)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// execCommand honest subset
// ---------------------------------------------------------------------------

const EXEC_SUPPORTED: &[&str] = &[
    "copy", "cut", "paste", "selectall", "delete", "inserttext", "bold", "italic",
    "underline",
];

fn selection_range(state: &Rc<RefCell<HostState>>) -> Option<veyra_dom::live_range::LiveRangeRef> {
    crate::selection::current_range(state)
}

fn selection_collapsed(state: &Rc<RefCell<HostState>>) -> bool {
    match selection_range(state) {
        None => true,
        Some(range) => {
            let range = range.borrow();
            Rc::ptr_eq(&range.start, &range.end) && range.start_offset == range.end_offset
        }
    }
}

fn selection_text(state: &Rc<RefCell<HostState>>) -> String {
    match selection_range(state) {
        None => String::new(),
        Some(range) => crate::range::range_text(&range.borrow()),
    }
}

/// Is the selection (or focus) inside an editable region?
fn editing_context(state: &Rc<RefCell<HostState>>) -> Option<NodeRef> {
    if state.borrow().shared.borrow().design_mode {
        let root = state.borrow().shared.borrow().document_root.clone();
        return document_element(&root).or(Some(root));
    }
    let anchor = selection_range(state).map(|r| r.borrow().start.clone());
    let active = state.borrow().shared.borrow().active_element.clone();
    for start in [anchor, active].into_iter().flatten() {
        let mut current = Some(start);
        while let Some(candidate) = current {
            if is_element(&candidate) {
                let tag = candidate
                    .borrow()
                    .tag_name_lower()
                    .unwrap_or_default();
                if tag == "input" || tag == "textarea" {
                    return Some(candidate);
                }
                let editable_attr = candidate
                    .borrow()
                    .get_attribute("contenteditable")
                    .map(str::to_string);
                if let Some(value) = editable_attr.as_deref() {
                    let value = value.to_ascii_lowercase();
                    if value == "true" || value.is_empty() || value == "plaintext-only" {
                        return Some(candidate);
                    }
                    if value == "false" {
                        break;
                    }
                }
            }
            current = parent_node(&candidate);
        }
    }
    None
}

fn exec_enabled(command: &str, state: &Rc<RefCell<HostState>>) -> bool {
    match command {
        "selectall" => true,
        "copy" => !selection_collapsed(state),
        "cut" | "delete" | "bold" | "italic" | "underline" => {
            !selection_collapsed(state) && editing_context(state).is_some()
        }
        "inserttext" => editing_context(state).is_some(),
        "paste" => {
            editing_context(state).is_some()
                && state
                    .borrow()
                    .shared
                    .borrow()
                    .clipboard
                    .as_ref()
                    .is_some_and(|store| !store.borrow().text.is_empty())
        }
        _ => false,
    }
}

fn insert_text_at_selection(
    text: &str,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> bool {
    let Some(range) = selection_range(state) else {
        return false;
    };
    if !selection_collapsed(state) {
        crate::selection::delete_range_contents(ctx, state, &range);
    }
    let (start, offset) = {
        let range = range.borrow();
        (range.start.clone(), range.start_offset)
    };
    let inserted = if matches!(start.borrow().kind, NodeKind::Text(_)) {
        // Splice into the text node at the offset (UTF-16
        // offsets approximated as chars — the range model).
        let mut content = match &start.borrow().kind {
            NodeKind::Text(t) => t.clone(),
            _ => String::new(),
        };
        let byte = content
            .char_indices()
            .nth(offset)
            .map(|(i, _)| i)
            .unwrap_or(content.len());
        content.insert_str(byte, text);
        if let NodeKind::Text(t) = &mut start.borrow_mut().kind {
            *t = content;
        }
        true
    } else if is_element(&start) || matches!(start.borrow().kind, NodeKind::DocumentFragment) {
        let child = start.borrow().children.get(offset).cloned();
        let _ = insert_before(&start, Node::text(text), child.as_ref());
        true
    } else {
        false
    };
    if inserted {
        mark_mutated(state);
        // Collapse after the inserted text.
        let new_offset = offset + text.chars().count();
        {
            let mut range = range.borrow_mut();
            range.start_offset = new_offset;
            range.end = range.start.clone();
            range.end_offset = new_offset;
        }
        crate::selection::queue_selectionchange(state);
    }
    inserted
}

fn wrap_selection(
    tag: &str,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> bool {
    let Some(range) = selection_range(state) else {
        return false;
    };
    let Ok(range_obj) = crate::range::range_with_state(range.clone(), ctx, state) else {
        return false;
    };
    let wrapper = Node::element(tag);
    let wrapper_value = BoaValue::from(wrap_node(&wrapper, ctx, state));
    // surroundContents throws when the range partially
    // selects a node; then fall back to extract+insert.
    if call_range_method(&range_obj, "surroundContents", &[wrapper_value.clone()], ctx) {
        mark_mutated(state);
        return true;
    }
    let extracted = {
        let Ok(method) = range_obj.get(js_string!("extractContents"), ctx) else {
            return false;
        };
        let Some(function) = method.as_object().and_then(JsFunction::from_object) else {
            return false;
        };
        match function.call(&BoaValue::from(range_obj.clone()), &[], ctx) {
            Ok(value) => value,
            Err(_) => return false,
        }
    };
    let wrapper_obj = wrap_node(&wrapper, ctx, state);
    if let Ok(append) = wrapper_obj.get(js_string!("appendChild"), ctx) {
        if let Some(function) = append.as_object().and_then(JsFunction::from_object) {
            let _ = function.call(&BoaValue::from(wrapper_obj), &[extracted], ctx);
        }
    }
    let ok = call_range_method(&range_obj, "insertNode", &[wrapper_value], ctx);
    if ok {
        mark_mutated(state);
    }
    ok
}

fn call_range_method(
    range_obj: &JsObject,
    name: &str,
    args: &[BoaValue],
    ctx: &mut Context,
) -> bool {
    let Ok(method) = range_obj.get(js_string!(name), ctx) else {
        return false;
    };
    let Some(function) = method.as_object().and_then(JsFunction::from_object) else {
        return false;
    };
    function
        .call(&BoaValue::from(range_obj.clone()), args, ctx)
        .is_ok()
}

fn install_exec_command(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    set_method(proto, ctx, state, "execCommand", 1, |this, args, state, ctx| {
        let root = this_node(this)?;
        let command = arg_string(args, 0, ctx)?.to_ascii_lowercase();
        let value = arg_string(args, 2, ctx).unwrap_or_default();
        let done = match command.as_str() {
            "selectall" => {
                let range = veyra_dom::live_range::new_live_range(
                    root.clone(),
                    0,
                    root.clone(),
                    root.borrow().children.len(),
                );
                crate::selection::set_selection(state, Some(range), false);
                true
            }
            "copy" | "cut" => {
                if selection_collapsed(state) {
                    false
                } else {
                    let text = selection_text(state);
                    let store = state.borrow().shared.borrow().clipboard.clone();
                    match store {
                        Some(store) => {
                            let origin = crate::bindings::clipboard_origin(state);
                            let mut store = store.borrow_mut();
                            store.text = text;
                            store.writer_origin = origin;
                            drop(store);
                            if command == "cut" {
                                if editing_context(state).is_some() {
                                    if let Some(range) = selection_range(state) {
                                        crate::selection::delete_range_contents(
                                            ctx, state, &range,
                                        );
                                    }
                                    true
                                } else {
                                    false
                                }
                            } else {
                                true
                            }
                        }
                        None => false,
                    }
                }
            }
            "paste" => {
                let text = state
                    .borrow()
                    .shared
                    .borrow()
                    .clipboard
                    .as_ref()
                    .map(|store| store.borrow().text.clone())
                    .unwrap_or_default();
                if text.is_empty() || editing_context(state).is_none() {
                    false
                } else {
                    insert_text_at_selection(&text, state, ctx)
                }
            }
            "delete" => {
                if selection_collapsed(state) || editing_context(state).is_none() {
                    false
                } else if let Some(range) = selection_range(state) {
                    crate::selection::delete_range_contents(ctx, state, &range);
                    true
                } else {
                    false
                }
            }
            "inserttext" => {
                if editing_context(state).is_none() {
                    false
                } else {
                    insert_text_at_selection(&value, state, ctx)
                }
            }
            "bold" => {
                editing_context(state).is_some()
                    && !selection_collapsed(state)
                    && wrap_selection("b", state, ctx)
            }
            "italic" => {
                editing_context(state).is_some()
                    && !selection_collapsed(state)
                    && wrap_selection("i", state, ctx)
            }
            "underline" => {
                editing_context(state).is_some()
                    && !selection_collapsed(state)
                    && wrap_selection("u", state, ctx)
            }
            _ => false,
        };
        Ok(js_bool(done))
    });
    set_method(
        proto,
        ctx,
        state,
        "queryCommandSupported",
        1,
        |this, args, _state, ctx| {
            let _root = this_node(this)?;
            let command = arg_string(args, 0, ctx)?.to_ascii_lowercase();
            Ok(js_bool(EXEC_SUPPORTED.contains(&command.as_str())))
        },
    );
    set_method(
        proto,
        ctx,
        state,
        "queryCommandEnabled",
        1,
        |this, args, state, ctx| {
            let _root = this_node(this)?;
            let command = arg_string(args, 0, ctx)?.to_ascii_lowercase();
            Ok(js_bool(exec_enabled(&command, state)))
        },
    );
    set_method(
        proto,
        ctx,
        state,
        "queryCommandState",
        1,
        |this, args, state, ctx| {
            let _root = this_node(this)?;
            let command = arg_string(args, 0, ctx)?.to_ascii_lowercase();
            let tags: &[&str] = match command.as_str() {
                "bold" => &["b", "strong"],
                "italic" => &["i", "em"],
                "underline" => &["u"],
                _ => return Ok(js_bool(false)),
            };
            let anchor = selection_range(state).map(|r| {
                let range = r.borrow();
                (range.start.clone(), range.start_offset)
            });
            if let Some((anchor, offset)) = anchor {
                // Ancestors of the anchor, plus the subtree
                // at the anchor offset (a range selecting a
                // whole <b> starts on its parent).
                let mut stack = vec![anchor.clone()];
                if is_element(&anchor) {
                    if let Some(child) = anchor.borrow().children.get(offset).cloned() {
                        stack.push(child);
                    }
                }
                while let Some(candidate) = stack.pop() {
                    if let Some(tag) = candidate.borrow().tag_name_lower() {
                        if tags.contains(&tag.as_str()) {
                            return Ok(js_bool(true));
                        }
                    }
                    stack.extend(candidate.borrow().children.iter().cloned());
                }
                let mut current = parent_node(&anchor);
                while let Some(candidate) = current {
                    if let Some(tag) = candidate.borrow().tag_name_lower() {
                        if tags.contains(&tag.as_str()) {
                            return Ok(js_bool(true));
                        }
                    }
                    current = parent_node(&candidate);
                }
            }
            Ok(js_bool(false))
        },
    );
    set_method(
        proto,
        ctx,
        state,
        "queryCommandValue",
        1,
        |this, args, _state, ctx| {
            let _root = this_node(this)?;
            let _command = arg_string(args, 0, ctx)?;
            Ok(js_str(""))
        },
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// DOMImplementation
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct DomImplementationData;
unsafe impl Trace for DomImplementationData {
    custom_trace!(this, _mark, {});
}
impl Finalize for DomImplementationData {}
impl JsData for DomImplementationData {}

fn dom_implementation_instance(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<JsObject, BoaError> {
    if let Some(obj) =
        get_from_refs(state, "__dom_implementation", ctx).and_then(|v| v.as_object())
    {
        return Ok(obj);
    }
    let proto = get_from_refs(state, "__dom_implementation_proto", ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("DOMImplementation prototype not installed"))?;
    let obj =
        ObjectInitializer::with_native_data_and_proto(DomImplementationData, proto, ctx).build();
    store_in_refs(
        state,
        "__dom_implementation",
        BoaValue::from(obj.clone()),
        ctx,
    );
    Ok(obj)
}

fn build_dom_implementation_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = ObjectInitializer::new(ctx).build();
    set_method(&proto, ctx, state, "hasFeature", 0, |_this, _args, _s, _c| {
        // Spec legacy: always true.
        Ok(js_bool(true))
    });
    set_method(
        &proto,
        ctx,
        state,
        "createDocumentType",
        3,
        |_this, args, state, ctx| {
            let qualified = arg_string(args, 0, ctx)?;
            let public_id = arg_string(args, 1, ctx)?;
            let system_id = arg_string(args, 2, ctx)?;
            veyra_dom::names::validate_qualified_name(&qualified, None).map_err(
                |name| {
                    throw_dom_exception(
                        ctx,
                        name,
                        &format!("createDocumentType: invalid name {qualified:?}"),
                    )
                },
            )?;
            let doctype = Node::document_type(&qualified, &public_id, &system_id);
            Ok(BoaValue::from(wrap_node(&doctype, ctx, state)))
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "createDocument",
        2,
        |_this, args, state, ctx| {
            let namespace = ns_arg(args.first(), ctx)?;
            let qualified = match args.get(1) {
                None => None,
                Some(v) if v.is_null() || v.is_undefined() => None,
                Some(_) => {
                    let text = arg_string(args, 1, ctx)?;
                    if text.is_empty() { None } else { Some(text) }
                }
            };
            let doc = Node::plain_document();
            if let Some(qualified) = qualified {
                veyra_dom::names::validate_qualified_name(
                    &qualified,
                    namespace.as_deref(),
                )
                .map_err(|name| {
                    throw_dom_exception(
                        ctx,
                        name,
                        &format!("createDocument: invalid qualified name {qualified:?}"),
                    )
                })?;
                let ns = Namespace::from_uri(namespace.as_deref())
                    .unwrap_or(Namespace::None);
                let root = Node::element_ns(&qualified, ns);
                let _ = append_child(&doc, root);
            }
            if let Some(doctype) = args.get(2).and_then(|v| {
                crate::bindings::value_to_node(v)
            }) {
                if matches!(doctype.borrow().kind, NodeKind::DocumentType { .. }) {
                    let first = doc.borrow().children.first().cloned();
                    let _ = insert_before(&doc, doctype, first.as_ref());
                }
            }
            Ok(BoaValue::from(wrap_node(&doc, ctx, state)))
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "createHTMLDocument",
        0,
        |_this, args, state, ctx| {
            let title = arg_string(args, 0, ctx).unwrap_or_default();
            let parsed = veyra_html::parse_document(
                "<!DOCTYPE html><html><head></head><body></body></html>",
            );
            let root = parsed.document.root;
            if !title.is_empty() {
                if let Some(head) = veyra_dom::get_elements_by_tag_name(&root, "head")
                    .into_iter()
                    .next()
                {
                    let title_el = Node::element("title");
                    let _ = append_child(&title_el, Node::text(&title));
                    let _ = append_child(&head, title_el);
                }
            }
            root.borrow_mut().document_content_type = Some("text/html".to_string());
            Ok(BoaValue::from(wrap_node(&root, ctx, state)))
        },
    );
    Ok(proto)
}

// ---------------------------------------------------------------------------
// FontFaceSet / FontFace
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct FontFaceSetData;
unsafe impl Trace for FontFaceSetData {
    custom_trace!(this, _mark, {});
}
impl Finalize for FontFaceSetData {}
impl JsData for FontFaceSetData {}

#[derive(Debug)]
struct FontFaceData {
    family: RefCell<String>,
    status: RefCell<String>,
}
unsafe impl Trace for FontFaceData {
    custom_trace!(this, _mark, {});
}
impl Finalize for FontFaceData {}
impl JsData for FontFaceData {}

fn font_face_set_instance(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<JsObject, BoaError> {
    if let Some(obj) = get_from_refs(state, "__font_face_set", ctx).and_then(|v| v.as_object())
    {
        return Ok(obj);
    }
    let proto = get_from_refs(state, "__font_face_set_proto", ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("FontFaceSet prototype not installed"))?;
    let obj = ObjectInitializer::with_native_data_and_proto(FontFaceSetData, proto, ctx).build();
    store_in_refs(state, "__font_face_set", BoaValue::from(obj.clone()), ctx);
    Ok(obj)
}

fn make_font_face(
    state: &Rc<RefCell<HostState>>,
    family: &str,
    status: &str,
    ctx: &mut Context,
) -> JsObject {
    let proto = get_from_refs(state, "__font_face_proto", ctx)
        .and_then(|v| v.as_object())
        .expect("FontFace prototype not installed");
    ObjectInitializer::with_native_data_and_proto(
        FontFaceData {
            family: RefCell::new(family.to_string()),
            status: RefCell::new(status.to_string()),
        },
        proto,
        ctx,
    )
    .build()
}

/// Registered faces: @font-face families from the document
/// sheets (status unloaded — the engine does not fetch
/// webfonts) plus faces added through `fonts.add()`.
fn registered_faces(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Vec<JsObject> {
    let root = state.borrow().shared.borrow().document_root.clone();
    let mut faces: Vec<JsObject> = crate::cssom_bindings::font_face_families(state, &root)
        .iter()
        .map(|family| make_font_face(state, family, "unloaded", ctx))
        .collect();
    if let Some(added) = get_from_refs(state, "__font_faces_added", ctx)
        .and_then(|v| v.as_object())
    {
        if let Ok(length) = added.get(js_string!("length"), ctx) {
            let length = length.to_number(ctx).unwrap_or(0.0) as usize;
            for i in 0..length {
                if let Ok(face) = added.get(i as u32, ctx) {
                    if let Some(face) = face.as_object() {
                        faces.push(face);
                    }
                }
            }
        }
    }
    faces
}

/// Parse the family list out of a CSS font shorthand
/// (`italic bold 16px/1.4 "My Font", serif`): families are
/// the comma list after the size token. A bare family name
/// (no size) is also accepted, as Chrome does.
fn font_shorthand_families(font: &str) -> Vec<String> {
    let font = font.trim();
    // Find the size token: contains a digit and a unit or %.
    let mut rest = font;
    for token in font.split_whitespace() {
        let is_size = token.chars().next().is_some_and(|c| c.is_ascii_digit())
            && (token.contains("px")
                || token.contains("pt")
                || token.contains("em")
                || token.contains('%')
                || token.contains('/'));
        if is_size {
            if let Some(pos) = font.find(token) {
                rest = font[pos + token.len()..].trim_start();
            }
            break;
        }
    }
    rest.split(',')
        .map(|f| f.trim().trim_matches(['"', '\'']).to_string())
        .filter(|f| !f.is_empty())
        .collect()
}

fn build_font_face_set_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let event_target = crate::navigator_window_bindings::event_target_proto(ctx, state)?;
    let proto = JsObject::from_proto_and_data(Some(event_target), ());
    let get = native_fn(ctx, "get status", 0, state, |_this, _a, _s, _c| {
        // No webfont loading ever starts: honestly "loaded"
        // (nothing pending), never a fake "loading".
        Ok(js_str("loaded"))
    });
    define_accessor(&proto, "status", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get ready", 0, state, |this, _a, _state, ctx| {
        promise_resolve(ctx, this.clone())
    });
    define_accessor(&proto, "ready", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get size", 0, state, |_this, _a, state, ctx| {
        Ok(BoaValue::from(registered_faces(state, ctx).len() as f64))
    });
    define_accessor(&proto, "size", Some(get), None, ctx)?;
    set_method(&proto, ctx, state, "check", 1, |_this, args, _state, ctx| {
        let font = arg_string(args, 0, ctx)?;
        let families = font_shorthand_families(&font);
        if families.is_empty() {
            return Err(type_error("FontFaceSet.check: invalid font shorthand"));
        }
        // Honest: true only when every named family is
        // actually available to the rasterizer (generic
        // families always resolve). @font-face faces are
        // unloaded, so they do not make check() true.
        Ok(js_bool(
            families
                .iter()
                .all(|f| veyra_paint::system_font_available(f)),
        ))
    });
    set_method(&proto, ctx, state, "load", 1, |_this, args, state, ctx| {
        // No webfont fetch: resolve with the registered
        // faces matching the family that are already loaded
        // (none — @font-face is unloaded), honestly empty
        // for webfonts; system families need no loading and
        // resolve empty per spec shape for available fonts.
        let _font = arg_string(args, 0, ctx)?;
        let _ = state;
        let empty = JsArray::from_iter(Vec::<BoaValue>::new(), ctx);
        promise_resolve(ctx, BoaValue::from(empty))
    });
    set_method(&proto, ctx, state, "add", 1, |this, args, state, ctx| {
        let Some(face) = args.first().and_then(|v| v.as_object()) else {
            return Err(type_error("FontFaceSet.add: argument is not a FontFace"));
        };
        if face.downcast_ref::<FontFaceData>().is_none() {
            return Err(type_error("FontFaceSet.add: argument is not a FontFace"));
        }
        let added = match get_from_refs(state, "__font_faces_added", ctx)
            .and_then(|v| v.as_object())
        {
            Some(added) => added,
            None => {
                let added: JsObject =
                    JsArray::from_iter(Vec::<BoaValue>::new(), ctx).into();
                store_in_refs(
                    state,
                    "__font_faces_added",
                    BoaValue::from(added.clone()),
                    ctx,
                );
                added
            }
        };
        let length = added
            .get(js_string!("length"), ctx)
            .ok()
            .and_then(|v| v.to_number(ctx).ok())
            .unwrap_or(0.0) as u32;
        let _ = added.set(length, BoaValue::from(face), false, ctx);
        Ok(this.clone())
    });
    set_method(&proto, ctx, state, "delete", 1, |_this, args, state, ctx| {
        let Some(face) = args.first().and_then(|v| v.as_object()) else {
            return Ok(js_bool(false));
        };
        let Some(added) =
            get_from_refs(state, "__font_faces_added", ctx).and_then(|v| v.as_object())
        else {
            return Ok(js_bool(false));
        };
        let length = added
            .get(js_string!("length"), ctx)
            .ok()
            .and_then(|v| v.to_number(ctx).ok())
            .unwrap_or(0.0) as usize;
        let mut kept: Vec<BoaValue> = Vec::new();
        let mut removed = false;
        for i in 0..length {
            if let Ok(item) = added.get(i as u32, ctx) {
                if item.as_object().is_some_and(|o| o == face) {
                    removed = true;
                } else {
                    kept.push(item);
                }
            }
        }
        let fresh = JsArray::from_iter(kept, ctx);
        store_in_refs(state, "__font_faces_added", BoaValue::from(fresh), ctx);
        Ok(js_bool(removed))
    });
    set_method(&proto, ctx, state, "clear", 0, |_this, _args, state, ctx| {
        store_in_refs(
            state,
            "__font_faces_added",
            BoaValue::from(JsArray::from_iter(Vec::<BoaValue>::new(), ctx)),
            ctx,
        );
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "has", 1, |_this, args, state, ctx| {
        let Some(face) = args.first().and_then(|v| v.as_object()) else {
            return Ok(js_bool(false));
        };
        Ok(js_bool(
            registered_faces(state, ctx).iter().any(|f| *f == face),
        ))
    });
    set_method(&proto, ctx, state, "forEach", 1, |this, args, state, ctx| {
        let Some(callback) = args
            .first()
            .and_then(|v| v.as_object())
            .and_then(JsFunction::from_object)
        else {
            return Err(type_error("FontFaceSet.forEach: callback is not callable"));
        };
        let this_arg = args.get(1).cloned().unwrap_or_else(|| this.clone());
        for face in registered_faces(state, ctx) {
            callback.call(
                &this_arg,
                &[
                    BoaValue::from(face.clone()),
                    BoaValue::from(face),
                    this.clone(),
                ],
                ctx,
            )?;
        }
        Ok(BoaValue::undefined())
    });
    // @@iterator over registered faces (snapshot per call).
    let iterator_fn = native_fn(ctx, "[Symbol.iterator]", 0, state, |_this, _a, state, ctx| {
        let faces: Vec<BoaValue> = registered_faces(state, ctx)
            .into_iter()
            .map(BoaValue::from)
            .collect();
        let array = JsArray::from_iter(faces, ctx);
        let iterator = array
            .get(JsSymbol::iterator(), ctx)?
            .as_object()
            .and_then(JsFunction::from_object)
            .ok_or_else(|| type_error("array iterator missing"))?;
        iterator.call(&BoaValue::from(array), &[], ctx)
    });
    let _ = proto.set(JsSymbol::iterator(), BoaValue::from(iterator_fn), false, ctx);
    Ok(proto)
}

fn build_font_face_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = ObjectInitializer::new(ctx).build();
    let get = native_fn(ctx, "get family", 0, state, |this, _a, _s, _c| {
        let obj = this
            .as_object()
            .filter(|o| o.downcast_ref::<FontFaceData>().is_some())
            .ok_or_else(|| type_error("getter called on a non-FontFace object"))?;
        let family = obj
            .downcast_ref::<FontFaceData>()
            .unwrap()
            .family
            .borrow()
            .clone();
        Ok(js_str(&family))
    });
    let set = native_fn(ctx, "set family", 1, state, |this, args, _s, ctx| {
        let obj = this
            .as_object()
            .filter(|o| o.downcast_ref::<FontFaceData>().is_some())
            .ok_or_else(|| type_error("setter called on a non-FontFace object"))?;
        let value = arg_string(args, 0, ctx)?;
        *obj.downcast_ref::<FontFaceData>().unwrap().family.borrow_mut() = value;
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "family", Some(get), Some(set), ctx)?;
    let get = native_fn(ctx, "get status", 0, state, |this, _a, _s, _c| {
        let obj = this
            .as_object()
            .filter(|o| o.downcast_ref::<FontFaceData>().is_some())
            .ok_or_else(|| type_error("getter called on a non-FontFace object"))?;
        let status = obj
            .downcast_ref::<FontFaceData>()
            .unwrap()
            .status
            .borrow()
            .clone();
        Ok(js_str(&status))
    });
    define_accessor(&proto, "status", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get loaded", 0, state, |this, _a, _s, ctx| {
        // Honest: a face that never loads resolves loaded
        // only when its status is loaded; unloaded faces
        // get a promise that resolves with the face when
        // load() is called — here it resolves immediately
        // with the face and status stays unloaded
        // (recorded remainder: no webfont fetch).
        promise_resolve(ctx, this.clone())
    });
    define_accessor(&proto, "loaded", Some(get), None, ctx)?;
    set_method(&proto, ctx, state, "load", 0, |this, _a, _s, ctx| {
        promise_resolve(ctx, this.clone())
    });
    Ok(proto)
}

/// Install the M246 interface globals through the registry:
/// DOMImplementation + FontFaceSet illegal, FontFace
/// constructible, NodeIterator illegal (proto from
/// treewalker).
pub(crate) fn install_batch_interfaces(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let impl_proto = build_dom_implementation_proto(ctx, state)?;
    store_in_refs(
        state,
        "__dom_implementation_proto",
        BoaValue::from(impl_proto.clone()),
        ctx,
    );
    let ctor = crate::interface_registry::build_illegal_constructor(
        ctx,
        state,
        "DOMImplementation",
        &impl_proto,
    )?;
    crate::interface_registry::define_interface_global(
        ctx,
        "DOMImplementation",
        BoaValue::from(ctor),
    )?;

    let font_face_proto = build_font_face_proto(ctx, state)?;
    store_in_refs(
        state,
        "__font_face_proto",
        BoaValue::from(font_face_proto.clone()),
        ctx,
    );
    let native = make_native(state, |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "Failed to construct 'FontFace': Please use the 'new' operator.",
            ));
        }
        let family = arg_string(args, 0, ctx)?;
        // Source is recorded nowhere: no webfont fetch, the
        // face stays unloaded (honest).
        Ok(BoaValue::from(make_font_face(state, &family, "unloaded", ctx)))
    });
    let ctor: JsFunction = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("FontFace")
        .length(2)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        crate::interface_registry::wire_interface(ctx, "FontFace", &font_face_proto, &ctor_obj)?;
    }
    crate::interface_registry::define_interface_global(ctx, "FontFace", BoaValue::from(ctor))?;

    let set_proto = build_font_face_set_proto(ctx, state)?;
    store_in_refs(
        state,
        "__font_face_set_proto",
        BoaValue::from(set_proto.clone()),
        ctx,
    );
    let ctor = crate::interface_registry::build_illegal_constructor(
        ctx,
        state,
        "FontFaceSet",
        &set_proto,
    )?;
    crate::interface_registry::define_interface_global(
        ctx,
        "FontFaceSet",
        BoaValue::from(ctor),
    )?;

    let iterator_proto = crate::treewalker::build_node_iterator_proto(ctx, state)?;
    store_in_refs(
        state,
        "__node_iterator_proto",
        BoaValue::from(iterator_proto.clone()),
        ctx,
    );
    let ctor = crate::interface_registry::build_illegal_constructor(
        ctx,
        state,
        "NodeIterator",
        &iterator_proto,
    )?;
    crate::interface_registry::define_interface_global(
        ctx,
        "NodeIterator",
        BoaValue::from(ctor),
    )?;

    // M248: TreeWalker ctor over the existing walker proto.
    if let Some(proto) = get_from_refs(state, "__treewalker_proto", ctx)
        .and_then(|v| v.as_object())
    {
        let ctor = crate::interface_registry::build_illegal_constructor(
            ctx,
            state,
            "TreeWalker",
            &proto,
        )?;
        crate::interface_registry::define_interface_global(
            ctx,
            "TreeWalker",
            BoaValue::from(ctor),
        )?;
    }

    // M248: CaretPosition proto + illegal ctor.
    let caret_proto = JsObject::with_object_proto(ctx.intrinsics());
    set_method(&caret_proto, ctx, state, "getClientRect", 0, |this, _args, _state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("getClientRect called on a non-CaretPosition object"));
        };
        let x = obj.get(js_string!("__x"), ctx).ok().and_then(|v| v.as_number()).unwrap_or(0.0);
        let y = obj.get(js_string!("__y"), ctx).ok().and_then(|v| v.as_number()).unwrap_or(0.0);
        let rect = JsObject::with_object_proto(ctx.intrinsics());
        for (name, value) in [
            ("x", x), ("y", y), ("width", 0.0), ("height", 0.0),
            ("top", y), ("left", x), ("right", x), ("bottom", y),
        ] {
            let _ = define_data(&rect, name, BoaValue::from(value), true, true, true, ctx);
        }
        Ok(BoaValue::from(rect))
    });
    store_in_refs(
        state,
        "__caret_position_proto",
        BoaValue::from(caret_proto.clone()),
        ctx,
    );
    let ctor = crate::interface_registry::build_illegal_constructor(
        ctx,
        state,
        "CaretPosition",
        &caret_proto,
    )?;
    crate::interface_registry::define_interface_global(
        ctx,
        "CaretPosition",
        BoaValue::from(ctor),
    )?;
    Ok(())
}
