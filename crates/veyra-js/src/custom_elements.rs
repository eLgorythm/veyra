//! M251: autonomous custom elements Tier 1.
//!
//! `window.customElements` registry (define/get/getName/
//! whenDefined/upgrade), constructor via the `[HTMLConstructor]`
//! seam (M242): `HTMLElement`'s native constructor returns the
//! element being constructed when called through `super()`
//! during a host-driven construction, and throws
//! `TypeError("Illegal constructor")` otherwise. Boa exposes no
//! `new.target` to native functions, so a direct `new X()`
//! after define throws the same TypeError — recorded remainder,
//! not faked.
//!
//! Lifecycle reactions: DOM insert/remove primitives report
//! through the `veyra_dom::reactions` sink, installed by the
//! native-call wrapper (`make_native`) around each native call
//! once a definition exists; reactions drain synchronously
//! after the native call that caused them (the browser-
//! observable order for appendChild/setAttribute), FIFO, tree
//! order within a subtree. `attributeChangedCallback` is
//! diff-driven: observed-attribute snapshots are compared
//! after each native call, which covers setAttribute,
//! reflected setters, dataset, and parser-set attributes
//! uniformly. Callback exceptions are swallowed (spec: report
//! the exception; Veyra has no window.onerror reporting path
//! for reactions yet — recorded).
//!
//! Honest scope: customized built-ins (`extends`) throw
//! `NotSupportedError`; `formAssociated` throws
//! `NotSupportedError` (form-associated elements are out of
//! scope); `attachInternals`/`ElementInternals` stay absent.
//! Shadow DOM Tier 1 exists (M180), so custom elements can
//! attachShadow in their constructor like any element.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use boa_engine::object::builtins::{JsArray, JsFunction};
use boa_engine::object::FunctionObjectBuilder;
use boa_engine::{Context, JsObject, JsString, JsValue as BoaValue, NativeFunction};
use veyra_dom::node::{Namespace, NodeKind, NodeRef};
use veyra_dom::reactions::ReactionEvent;

use crate::bindings::{
    arg_node, arg_string, construct_dom_exception, deferred_promise, define_data,
    get_from_refs, is_connected_node, js_str, reject_deferred, resolve_deferred, set_method,
    store_in_refs, throw_dom_exception, type_error, wrap_node,
};
use crate::runtime::{HostState, JsError};

pub(crate) struct Definition {
    name: String,
    observed: Vec<String>,
}

pub(crate) struct Upgraded {
    node: NodeRef,
    name: String,
    connected: bool,
    failed: bool,
    attrs: HashMap<String, Option<String>>,
}

pub(crate) enum Reaction {
    Connected(usize),
    Disconnected(usize),
    AttributeChanged {
        ptr: usize,
        name: String,
        old: Option<String>,
        new: Option<String>,
    },
    Adopted(usize),
}

#[derive(Default)]
pub(crate) struct CeState {
    definitions: Vec<Definition>,
    upgraded: HashMap<usize, Upgraded>,
    order: Vec<usize>,
    events: VecDeque<ReactionEvent>,
    reactions: VecDeque<Reaction>,
    pending_construct: Vec<JsObject>,
    draining: bool,
    processing: bool,
    when_defined_waiters: Vec<(String, u64)>,
}

const RESERVED_NAMES: &[&str] = &[
    "annotation-xml",
    "color-profile",
    "font-face",
    "font-face-src",
    "font-face-uri",
    "font-face-format",
    "font-face-name",
    "missing-glyph",
];

/// Valid custom element name (HTML Standard, simplified
/// PCENChar set: ASCII lowercase start, hyphen required,
/// `[a-z0-9._-]` after; reserved names excluded).
pub(crate) fn valid_custom_element_name(name: &str) -> bool {
    if RESERVED_NAMES.contains(&name) || !name.contains('-') {
        return false;
    }
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() => {}
        _ => return false,
    }
    name.chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

fn definition<'a>(state: &'a HostState, name: &str) -> Option<&'a Definition> {
    state.ce.definitions.iter().find(|d| d.name == name)
}

fn ctor_of(state: &Rc<RefCell<HostState>>, name: &str, ctx: &mut Context) -> Option<JsObject> {
    get_from_refs(state, &format!("__ce_ctor_{name}"), ctx).and_then(|v| v.as_object())
}

/// Prototype for a defined custom element tag, if any
/// (`prototype_for` hook in bindings.rs).
pub(crate) fn custom_proto_for(
    state: &Rc<RefCell<HostState>>,
    tag: &str,
    ctx: &mut Context,
) -> Option<JsObject> {
    if !state.borrow().ce_active.get() {
        return None;
    }
    if definition(&state.borrow(), tag).is_none() {
        return None;
    }
    let ctor = ctor_of(state, tag, ctx)?;
    ctor.get(JsString::from("prototype"), ctx)
        .ok()
        .and_then(|v| v.as_object())
}

fn subtree_preorder(root: &NodeRef, out: &mut Vec<NodeRef>) {
    out.push(root.clone());
    let (children, shadow) = {
        let b = root.borrow();
        (b.children.clone(), b.shadow_root.clone())
    };
    for child in children {
        subtree_preorder(&child, out);
    }
    if let Some(shadow) = shadow {
        subtree_preorder(&shadow, out);
    }
}

fn candidate_name(node: &NodeRef) -> Option<String> {
    let b = node.borrow();
    if !matches!(b.kind, NodeKind::Element(_)) {
        return None;
    }
    if !matches!(b.namespace(), Some(Namespace::Html)) {
        return None;
    }
    let tag = b.tag_name_lower()?;
    if valid_custom_element_name(&tag) {
        Some(tag)
    } else {
        None
    }
}

/// Run the constructor for `node` (already defined), mark it
/// upgraded, enqueue initial attributeChanged reactions.
/// Constructor exceptions mark the element failed (spec:
/// report + failed custom element state), never propagate.
fn construct_element(state: &Rc<RefCell<HostState>>, ctx: &mut Context, node: &NodeRef, name: &str) {
    let ptr = Rc::as_ptr(node) as usize;
    let observed = definition(&state.borrow(), name)
        .map(|d| d.observed.clone())
        .unwrap_or_default();
    let snapshot: HashMap<String, Option<String>> = observed
        .iter()
        .map(|a| (a.clone(), node.borrow().get_attribute(a).map(str::to_string)))
        .collect();
    {
        let mut st = state.borrow_mut();
        st.ce.upgraded.insert(
            ptr,
            Upgraded {
                node: node.clone(),
                name: name.to_string(),
                connected: false,
                failed: false,
                attrs: snapshot.clone(),
            },
        );
        st.ce.order.push(ptr);
    }
    veyra_dom::reactions::mark_upgraded(node);
    let wrapper = wrap_node(node, ctx, state);
    // Upgrade of an already-wrapped element (parser-created):
    // the cached wrapper still chains to HTMLUnknownElement —
    // re-prototype it to the constructor's prototype.
    if let Some(ctor_obj) = ctor_of(state, name, ctx) {
        if let Ok(proto) = ctor_obj.get(JsString::from("prototype"), ctx) {
            if let Some(proto) = proto.as_object() {
                wrapper.set_prototype(Some(proto));
            }
        }
    }
    let mut failed = false;
    if let Some(ctor_obj) = ctor_of(state, name, ctx) {
        if let Some(ctor) = JsFunction::from_object(ctor_obj) {
            state.borrow_mut().ce.pending_construct.push(wrapper.clone());
            let result = ctor.construct(&[], None, ctx);
            // HTMLElement's native constructor pops the pending
            // element on super(); if the constructor never
            // called super, clear it here.
            {
                let mut st = state.borrow_mut();
                if st
                    .ce
                    .pending_construct
                    .last()
                    .map(|o| o == &wrapper)
                    .unwrap_or(false)
                {
                    st.ce.pending_construct.pop();
                }
            }
            match result {
                Ok(obj) if obj == wrapper => {}
                _ => failed = true,
            }
        } else {
            failed = true;
        }
    } else {
        failed = true;
    }
    if failed {
        if let Some(u) = state.borrow_mut().ce.upgraded.get_mut(&ptr) {
            u.failed = true;
        }
        return;
    }
    // Initial attributeChanged for observed attributes present
    // at upgrade (spec upgrade reaction order: constructor,
    // attributeChanged, connected).
    let mut st = state.borrow_mut();
    for attr in &observed {
        if let Some(Some(value)) = snapshot.get(attr) {
            st.ce.reactions.push_back(Reaction::AttributeChanged {
                ptr,
                name: attr.clone(),
                old: None,
                new: Some(value.clone()),
            });
        }
    }
}

fn maybe_connect(state: &Rc<RefCell<HostState>>, node: &NodeRef, connected: bool) {
    let ptr = Rc::as_ptr(node) as usize;
    if !connected {
        return;
    }
    let mut st = state.borrow_mut();
    if let Some(u) = st.ce.upgraded.get_mut(&ptr) {
        if !u.connected && !u.failed {
            u.connected = true;
            st.ce.reactions.push_back(Reaction::Connected(ptr));
        }
    }
}

fn upgrade_subtree(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    root: &NodeRef,
    connected: bool,
) {
    let mut nodes = Vec::new();
    subtree_preorder(root, &mut nodes);
    for node in nodes {
        let ptr = Rc::as_ptr(&node) as usize;
        let already = state.borrow().ce.upgraded.contains_key(&ptr);
        if !already {
            if let Some(name) = candidate_name(&node) {
                if definition(&state.borrow(), &name).is_some() {
                    construct_element(state, ctx, &node, &name);
                }
            }
        }
        maybe_connect(state, &node, connected);
    }
}

fn disconnect_subtree(state: &Rc<RefCell<HostState>>, root: &NodeRef, was_connected: bool) {
    if !was_connected {
        return;
    }
    let mut nodes = Vec::new();
    subtree_preorder(root, &mut nodes);
    let mut st = state.borrow_mut();
    for node in nodes {
        let ptr = Rc::as_ptr(&node) as usize;
        if let Some(u) = st.ce.upgraded.get_mut(&ptr) {
            if u.connected {
                u.connected = false;
                if !u.failed {
                    st.ce.reactions.push_back(Reaction::Disconnected(ptr));
                }
            }
        }
    }
}

fn scan_attribute_changes(state: &Rc<RefCell<HostState>>) {
    let order = state.borrow().ce.order.clone();
    for ptr in order {
        let (node, observed, snapshot) = {
            let st = state.borrow();
            let Some(u) = st.ce.upgraded.get(&ptr) else {
                continue;
            };
            if u.failed {
                continue;
            }
            let observed = definition(&st, &u.name)
                .map(|d| d.observed.clone())
                .unwrap_or_default();
            (u.node.clone(), observed, u.attrs.clone())
        };
        for attr in observed {
            let current = node.borrow().get_attribute(&attr).map(str::to_string);
            let old = snapshot.get(&attr).cloned().unwrap_or(None);
            if current != old {
                let mut st = state.borrow_mut();
                if let Some(u) = st.ce.upgraded.get_mut(&ptr) {
                    u.attrs.insert(attr.clone(), current.clone());
                }
                st.ce.reactions.push_back(Reaction::AttributeChanged {
                    ptr,
                    name: attr,
                    old,
                    new: current,
                });
            }
        }
    }
}

fn call_callback(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    ptr: usize,
    callback: &str,
    args: &[BoaValue],
) {
    let node = {
        let st = state.borrow();
        match st.ce.upgraded.get(&ptr) {
            Some(u) if !u.failed => u.node.clone(),
            _ => return,
        }
    };
    let wrapper = wrap_node(&node, ctx, state);
    if let Ok(value) = wrapper.get(JsString::from(callback), ctx) {
        if let Some(func) = value.as_object().and_then(JsFunction::from_object) {
            let _ = func.call(&BoaValue::from(wrapper), args, ctx);
        }
    }
}

fn drain_reactions(state: &Rc<RefCell<HostState>>, ctx: &mut Context) {
    if state.borrow().ce.draining {
        return;
    }
    state.borrow_mut().ce.draining = true;
    loop {
        let reaction = state.borrow_mut().ce.reactions.pop_front();
        let Some(reaction) = reaction else { break };
        match reaction {
            Reaction::Connected(ptr) => call_callback(state, ctx, ptr, "connectedCallback", &[]),
            Reaction::Disconnected(ptr) => {
                call_callback(state, ctx, ptr, "disconnectedCallback", &[])
            }
            Reaction::AttributeChanged {
                ptr,
                name,
                old,
                new,
            } => {
                let args = [
                    js_str(&name),
                    old.map(|v| js_str(&v)).unwrap_or_else(BoaValue::null),
                    new.map(|v| js_str(&v)).unwrap_or_else(BoaValue::null),
                    BoaValue::null(),
                ];
                call_callback(state, ctx, ptr, "attributeChangedCallback", &args);
            }
            Reaction::Adopted(ptr) => {
                let doc = state.borrow().shared.borrow().document_root.clone();
                let doc_value = BoaValue::from(wrap_node(&doc, ctx, state));
                call_callback(
                    state,
                    ctx,
                    ptr,
                    "adoptedCallback",
                    &[doc_value.clone(), doc_value],
                );
            }
        }
    }
    state.borrow_mut().ce.draining = false;
}

/// Process queued DOM events + attribute diffs + reactions
/// until quiescent. Called by the native-call wrapper after
/// each native call (once a definition exists) and directly
/// by define/upgrade/createElement/adoptNode.
pub(crate) fn process_all(state: &Rc<RefCell<HostState>>, ctx: &mut Context) {
    if !state.borrow().ce_active.get() || state.borrow().ce.processing {
        // Reentrant call from inside a lifecycle callback (via
        // a native getter/method): the outer loop picks up any
        // new events/reactions; looping here would deadlock
        // against the outer drain.
        return;
    }
    state.borrow_mut().ce.processing = true;
    loop {
        let event = state.borrow_mut().ce.events.pop_front();
        match event {
            Some(ReactionEvent::Inserted(root, connected)) => {
                upgrade_subtree(state, ctx, &root, connected)
            }
            Some(ReactionEvent::Removed(root, was_connected)) => {
                disconnect_subtree(state, &root, was_connected)
            }
            None => {}
        }
        scan_attribute_changes(state);
        drain_reactions(state, ctx);
        if state.borrow().ce.events.is_empty() && state.borrow().ce.reactions.is_empty() {
            break;
        }
    }
    state.borrow_mut().ce.processing = false;
}

/// Install the DOM reaction sink routing events into this
/// realm's queue; returns the previous sink for restore.
pub(crate) fn install_sink(
    state: &Rc<RefCell<HostState>>,
) -> Option<veyra_dom::reactions::ReactionSink> {
    let state = state.clone();
    let sink: veyra_dom::reactions::ReactionSink = Rc::new(move |event| {
        state.borrow_mut().ce.events.push_back(event);
    });
    veyra_dom::reactions::set_sink(Some(sink))
}

pub(crate) fn restore_sink(prev: Option<veyra_dom::reactions::ReactionSink>) {
    veyra_dom::reactions::set_sink(prev);
}

/// `document.createElement` / `createElementNS` hook: if the
/// tag is defined, construct the custom element now.
pub(crate) fn create_element_hook(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    node: &NodeRef,
) -> Option<JsObject> {
    if !state.borrow().ce_active.get() {
        return None;
    }
    let name = candidate_name(node)?;
    if definition(&state.borrow(), &name).is_none() {
        return None;
    }
    construct_element(state, ctx, node, &name);
    let wrapper = wrap_node(node, ctx, state);
    process_all(state, ctx);
    Some(wrapper)
}

/// `document.adoptNode` hook: adoptedCallback after the
/// removal's disconnectedCallback.
pub(crate) fn on_adopt(state: &Rc<RefCell<HostState>>, ctx: &mut Context, node: &NodeRef) {
    if !state.borrow().ce_active.get() {
        return;
    }
    process_all(state, ctx);
    let ptr = Rc::as_ptr(node) as usize;
    let mut nodes = Vec::new();
    subtree_preorder(node, &mut nodes);
    {
        let mut st = state.borrow_mut();
        for n in nodes {
            let p = Rc::as_ptr(&n) as usize;
            if st.ce.upgraded.contains_key(&p) {
                st.ce.reactions.push_back(Reaction::Adopted(p));
            }
        }
    }
    let _ = ptr;
    drain_reactions(state, ctx);
}

/// The `[HTMLConstructor]` native for `HTMLElement`: returns
/// the element being constructed on `super()`, else throws.
pub(crate) fn build_html_element_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    proto: &JsObject,
) -> Result<JsFunction, JsError> {
    let state = state.clone();
    let closure = move |_this: &BoaValue, _args: &[BoaValue], _ctx: &mut Context| {
        let pending = state.borrow_mut().ce.pending_construct.pop();
        match pending {
            Some(obj) => Ok(BoaValue::from(obj)),
            None => Err(type_error("Illegal constructor")),
        }
    };
    // SAFETY: same invariant as `make_native` — captures only
    // `Rc<RefCell<HostState>>`.
    let native = unsafe { NativeFunction::from_closure(closure) };
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("HTMLElement")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        crate::interface_registry::wire_interface(ctx, "HTMLElement", proto, &ctor_obj)?;
    }
    Ok(ctor)
}

fn proto_chain_contains(obj: &JsObject, target: &JsObject) -> bool {
    let mut current = obj.prototype();
    let mut seen = HashSet::new();
    while let Some(p) = current {
        if &p == target {
            return true;
        }
        if !seen.insert(p.clone()) {
            return false;
        }
        current = p.prototype();
    }
    false
}

pub(crate) fn install_custom_elements(
    global: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let proto = JsObject::from_proto_and_data(
        Some(ctx.intrinsics().constructors().object().prototype()),
        (),
    );
    set_method(&proto, ctx, state, "define", 2, |_this, args, state, ctx| {
        let name = arg_string(args, 0, ctx)?;
        if !valid_custom_element_name(&name) {
            return Err(throw_dom_exception(
                ctx,
                "SyntaxError",
                &format!("'{name}' is not a valid custom element name"),
            ));
        }
        let ctor_obj = args
            .get(1)
            .and_then(|v| v.as_object())
            .filter(|o| JsFunction::from_object(o.clone()).is_some())
            .ok_or_else(|| type_error("define: constructor is not a function"))?;
        // options.extends: customized built-ins unsupported.
        if let Some(options) = args.get(2).and_then(|v| v.as_object()) {
            let extends = options.get(JsString::from("extends"), ctx)?;
            if !extends.is_undefined() {
                return Err(throw_dom_exception(
                    ctx,
                    "NotSupportedError",
                    "customized built-in elements (extends) are not supported",
                ));
            }
        }
        {
            let st = state.borrow();
            if definition(&st, &name).is_some() {
                return Err(throw_dom_exception(
                    ctx,
                    "NotSupportedError",
                    &format!("custom element '{name}' is already defined"),
                ));
            }
            for def in &st.ce.definitions {
                if let Some(existing) = ctor_of(state, &def.name, ctx) {
                    if existing == ctor_obj {
                        return Err(throw_dom_exception(
                            ctx,
                            "NotSupportedError",
                            "constructor is already used for another custom element",
                        ));
                    }
                }
            }
        }
        // Constructor must extend HTMLElement (directly or via
        // another registered custom element constructor).
        let html_proto = get_from_refs(state, "__html_element_proto", ctx)
            .and_then(|v| v.as_object())
            .ok_or_else(|| type_error("HTMLElement prototype missing"))?;
        let ctor_proto = ctor_obj
            .get(JsString::from("prototype"), ctx)?
            .as_object()
            .ok_or_else(|| type_error("define: constructor.prototype is not an object"))?;
        if !proto_chain_contains(&ctor_proto, &html_proto) {
            return Err(type_error(
                "define: constructor must extend HTMLElement",
            ));
        }
        let parent_ctor = ctor_obj.prototype();
        let html_ctor = ctx
            .global_object()
            .get(JsString::from("HTMLElement"), ctx)?
            .as_object();
        let parent_ok = match (&parent_ctor, &html_ctor) {
            (Some(p), Some(h)) if p == h => true,
            (Some(p), _) => {
                let st = state.borrow();
                st.ce
                    .definitions
                    .iter()
                    .any(|def| ctor_of(state, &def.name, ctx).as_ref() == Some(p))
            }
            _ => false,
        };
        if !parent_ok {
            return Err(type_error(
                "define: constructor must extend HTMLElement or another custom element",
            ));
        }
        // formAssociated: out of scope, explicit.
        let form_associated = ctor_obj.get(JsString::from("formAssociated"), ctx)?;
        if form_associated.to_boolean() {
            return Err(throw_dom_exception(
                ctx,
                "NotSupportedError",
                "form-associated custom elements are not supported",
            ));
        }
        // observedAttributes read once at define (spec).
        let mut observed = Vec::new();
        let observed_value = ctor_obj.get(JsString::from("observedAttributes"), ctx)?;
        if !observed_value.is_undefined() && !observed_value.is_null() {
            let array = observed_value
                .as_object()
                .and_then(|o| JsArray::from_object(o).ok())
                .ok_or_else(|| type_error("define: observedAttributes is not an array"))?;
            for i in 0..array.length(ctx)? {
                observed.push(array.get(i, ctx)?.to_string(ctx)?.to_std_string_lossy());
            }
        }
        store_in_refs(
            state,
            &format!("__ce_ctor_{name}"),
            BoaValue::from(ctor_obj.clone()),
            ctx,
        );
        {
            let mut st = state.borrow_mut();
            st.ce.definitions.push(Definition {
                name: name.clone(),
                observed,
            });
            st.ce_active.set(true);
        }
        let document_root = state.borrow().shared.borrow().document_root.clone();
        veyra_dom::reactions::register_defined(&document_root, &name);
        // M268: :defined matching changed — cached styles
        // computed before define are stale.
        crate::bindings::bump_style_generation(state);
        // Resolve whenDefined waiters.
        let waiters: Vec<u64> = {
            let mut st = state.borrow_mut();
            let mut taken = Vec::new();
            st.ce.when_defined_waiters.retain(|(n, id)| {
                if n == &name {
                    taken.push(*id);
                    false
                } else {
                    true
                }
            });
            taken
        };
        for id in waiters {
            resolve_deferred(ctx, state, id, BoaValue::from(ctor_obj.clone()));
        }
        // Upgrade matching elements already in the document.
        upgrade_subtree(state, ctx, &document_root, true);
        process_all(state, ctx);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "get", 1, |_this, args, state, ctx| {
        let name = arg_string(args, 0, ctx)?;
        match ctor_of(state, &name, ctx) {
            Some(ctor) if definition(&state.borrow(), &name).is_some() => {
                Ok(BoaValue::from(ctor))
            }
            _ => Ok(BoaValue::undefined()),
        }
    });
    set_method(&proto, ctx, state, "getName", 1, |_this, args, state, ctx| {
        let Some(target) = args.first().and_then(|v| v.as_object()) else {
            return Ok(BoaValue::null());
        };
        let names: Vec<String> = state
            .borrow()
            .ce
            .definitions
            .iter()
            .map(|d| d.name.clone())
            .collect();
        for name in names {
            if ctor_of(state, &name, ctx).as_ref() == Some(&target) {
                return Ok(js_str(&name));
            }
        }
        Ok(BoaValue::null())
    });
    set_method(&proto, ctx, state, "whenDefined", 1, |_this, args, state, ctx| {
        let name = arg_string(args, 0, ctx)?;
        let (promise, id) = deferred_promise(ctx, state)?;
        if !valid_custom_element_name(&name) {
            let reason = construct_dom_exception(
                ctx,
                "SyntaxError",
                &format!("'{name}' is not a valid custom element name"),
            )?;
            reject_deferred(ctx, state, id, reason);
        } else if let Some(ctor) = ctor_of(state, &name, ctx)
            .filter(|_| definition(&state.borrow(), &name).is_some())
        {
            resolve_deferred(ctx, state, id, BoaValue::from(ctor));
        } else {
            state
                .borrow_mut()
                .ce
                .when_defined_waiters
                .push((name, id));
        }
        Ok(promise)
    });
    set_method(&proto, ctx, state, "upgrade", 1, |_this, args, state, ctx| {
        let root = arg_node(args, 0)?;
        let connected = is_connected_node(&root);
        upgrade_subtree(state, ctx, &root, connected);
        process_all(state, ctx);
        Ok(BoaValue::undefined())
    });
    let ctor = crate::interface_registry::build_illegal_constructor(
        ctx,
        state,
        "CustomElementRegistry",
        &proto,
    )?;
    crate::interface_registry::define_interface_global(
        ctx,
        "CustomElementRegistry",
        BoaValue::from(ctor),
    )?;
    let registry = JsObject::from_proto_and_data(Some(proto), ());
    define_data(
        global,
        "customElements",
        BoaValue::from(registry),
        true,
        true,
        true,
        ctx,
    )?;
    Ok(())
}
