//! `HTMLDialogElement` (M222): show/showModal/close, open and
//! returnValue, modal top-layer flag on the DOM node (paint and
//! hit-test read it), focus into the dialog on open, `close`
//! event. Tier 1: the `close` event fires synchronously (spec
//! queues a task), no focus trap beyond initial focus, and
//! removing the `open` attribute does not fire `close`.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{Context, JsError as BoaError, JsObject, JsValue as BoaValue};
use veyra_dom::{descendants_inclusive, NodeRef};

use crate::bindings::{
    arg_string, define_accessor, focus_element, is_connected_node, js_bool, js_str, mark_mutated,
    native_fn, set_method, this_node, throw_dom_exception,
};
use crate::runtime::{HostState, JsError};

fn invalid_state(ctx: &mut Context, msg: &str) -> BoaError {
    throw_dom_exception(ctx, "InvalidStateError", msg)
}

fn is_open(node: &NodeRef) -> bool {
    node.borrow().get_attribute("open").is_some()
}

/// Close `node` (shared by close(), Esc, and form method=dialog).
/// No-op when not open. Fires `close` after state settles.
pub(crate) fn close_dialog(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    return_value: Option<String>,
) {
    if !is_open(node) {
        return;
    }
    {
        let mut borrowed = node.borrow_mut();
        borrowed.remove_attribute("open");
        borrowed.dialog_modal = false;
        borrowed.dialog_top_seq = 0;
        if let Some(v) = return_value {
            borrowed.dialog_return_value = v;
        }
    }
    mark_mutated(state);
    crate::events::dispatch_js_event(ctx, state, node, "close", false, false);
}

/// The topmost modal dialog in the document, if any (Esc target).
pub(crate) fn topmost_modal(state: &Rc<RefCell<HostState>>) -> Option<NodeRef> {
    let root = state.borrow().shared.borrow().document_root.clone();
    descendants_inclusive(&root)
        .into_iter()
        .filter(|n| n.borrow().dialog_modal && is_open(n))
        .max_by_key(|n| n.borrow().dialog_top_seq)
}

fn focus_into_dialog(ctx: &mut Context, state: &Rc<RefCell<HostState>>, node: &NodeRef) {
    // Spec: autofocus descendant, else first focusable, else the
    // dialog itself.
    let descendants = descendants_inclusive(node);
    let autofocus = descendants.iter().skip(1).find(|n| {
        n.borrow().get_attribute("autofocus").is_some()
    });
    if let Some(target) = autofocus {
        focus_element(state, target, ctx);
        return;
    }
    for candidate in descendants.iter().skip(1) {
        let tag = candidate.borrow().tag_name_lower().unwrap_or_default();
        let focusable = matches!(tag.as_str(), "input" | "textarea" | "select" | "button")
            || (tag == "a" && candidate.borrow().get_attribute("href").is_some())
            || candidate.borrow().get_attribute("tabindex").is_some();
        if focusable && candidate.borrow().get_attribute("disabled").is_none() {
            focus_element(state, candidate, ctx);
            return;
        }
    }
    focus_element(state, node, ctx);
}

pub(crate) fn install_dialog_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // open: reflected boolean.
    let get = native_fn(ctx, "get open", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        Ok(js_bool(is_open(&node)))
    });
    let set = native_fn(ctx, "set open", 1, state, |this, args, state, _ctx| {
        let node = this_node(this)?;
        let value = args.first().map(|v| v.to_boolean()).unwrap_or(false);
        {
            let mut borrowed = node.borrow_mut();
            if value {
                borrowed.set_attribute("open", "");
            } else {
                borrowed.remove_attribute("open");
                borrowed.dialog_modal = false;
                borrowed.dialog_top_seq = 0;
            }
        }
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "open", Some(get), Some(set), ctx)?;

    // returnValue: plain slot, initial "".
    let get = native_fn(ctx, "get returnValue", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let v = node.borrow().dialog_return_value.clone();
        Ok(js_str(&v))
    });
    let set = native_fn(ctx, "set returnValue", 1, state, |this, args, _state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        node.borrow_mut().dialog_return_value = value;
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "returnValue", Some(get), Some(set), ctx)?;

    set_method(proto, ctx, state, "show", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        if is_open(&node) {
            if node.borrow().dialog_modal {
                return Err(invalid_state(ctx, "show() on a modal dialog"));
            }
            return Ok(BoaValue::undefined());
        }
        node.borrow_mut().set_attribute("open", "");
        mark_mutated(state);
        focus_into_dialog(ctx, state, &node);
        Ok(BoaValue::undefined())
    });

    set_method(proto, ctx, state, "showModal", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        if is_open(&node) {
            return Err(invalid_state(ctx, "showModal() on an open dialog"));
        }
        if !is_connected_node(&node) {
            return Err(invalid_state(ctx, "showModal() on a disconnected dialog"));
        }
        let root = state.borrow().shared.borrow().document_root.clone();
        let seq = descendants_inclusive(&root)
            .iter()
            .map(|n| n.borrow().dialog_top_seq)
            .max()
            .unwrap_or(0)
            + 1;
        {
            let mut borrowed = node.borrow_mut();
            borrowed.set_attribute("open", "");
            borrowed.dialog_modal = true;
            borrowed.dialog_top_seq = seq;
        }
        mark_mutated(state);
        focus_into_dialog(ctx, state, &node);
        Ok(BoaValue::undefined())
    });

    set_method(proto, ctx, state, "close", 0, |this, args, state, ctx| {
        let node = this_node(this)?;
        let return_value = match args.first() {
            Some(v) if !v.is_undefined() => Some(arg_string(args, 0, ctx)?),
            _ => None,
        };
        close_dialog(ctx, state, &node, return_value);
        Ok(BoaValue::undefined())
    });
    Ok(())
}
