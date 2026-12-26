//! M251: custom-element reaction events + `:defined` state.
//!
//! The DOM crate has no JS; lifecycle reactions are reported
//! through a thread-local sink the JS layer installs around
//! native calls (the `live_range` thread-local pattern). With
//! no sink installed (parser, engine-internal mutation) events
//! are dropped — elements parsed before `define()` are
//! upgraded by the define-time tree walk, and parser-inserted
//! elements after define upgrade on first JS-visible insertion
//! or `customElements.upgrade()`; recorded Tier 1 remainder.
//!
//! `:defined` state is keyed by document-root pointer so one
//! tab's definitions do not leak into another tab's style
//! matching on the same thread, plus a set of upgraded node
//! pointers (detached upgraded elements are `:defined`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::node::{parent_node, NodeKind, NodeRef};

#[derive(Debug, Clone)]
pub enum ReactionEvent {
    /// A subtree root was inserted (append/insert/replace).
    /// The flag is connectedness AT EMIT TIME: events are
    /// drained after the native call, by which time the node
    /// may have moved again (fragment parse -> insert), so
    /// processing must not re-derive it from the live tree.
    Inserted(NodeRef, bool),
    /// A subtree root was removed or detached (move = remove
    /// then insert, matching the DOM algorithms), with
    /// connectedness before removal.
    Removed(NodeRef, bool),
}

/// Connected = shadow-including ancestor chain reaches a
/// Document node.
pub fn is_connected(node: &NodeRef) -> bool {
    let mut current = node.clone();
    loop {
        if matches!(current.borrow().kind, NodeKind::Document) {
            return true;
        }
        match crate::node::composed_parent(&current) {
            Some(p) => current = p,
            None => return false,
        }
    }
}

pub type ReactionSink = Rc<dyn Fn(ReactionEvent)>;

thread_local! {
    static SINK: RefCell<Option<ReactionSink>> = const { RefCell::new(None) };
    /// document-root ptr -> defined custom element names.
    static DEFINED: RefCell<HashMap<usize, HashSet<String>>> =
        RefCell::new(HashMap::new());
    /// Upgraded (or failed-upgrade) node pointers.
    static UPGRADED: RefCell<HashSet<usize>> = RefCell::new(HashSet::new());
}

/// Install `sink`, returning the previous one for restore.
pub fn set_sink(sink: Option<ReactionSink>) -> Option<ReactionSink> {
    SINK.with(|s| std::mem::replace(&mut *s.borrow_mut(), sink))
}

pub fn emit(event: ReactionEvent) {
    let sink = SINK.with(|s| s.borrow().clone());
    if let Some(sink) = sink {
        sink(event);
    }
}

pub fn register_defined(document_root: &NodeRef, name: &str) {
    let key = Rc::as_ptr(document_root) as usize;
    DEFINED.with(|d| {
        d.borrow_mut()
            .entry(key)
            .or_default()
            .insert(name.to_string());
    });
}

pub fn mark_upgraded(node: &NodeRef) {
    UPGRADED.with(|u| {
        u.borrow_mut().insert(Rc::as_ptr(node) as usize);
    });
}

/// `:defined` matching: non-custom elements are always
/// defined; a hyphenated HTML element is defined when it has
/// been upgraded or its name is defined in its document.
pub fn is_defined(node: &NodeRef) -> bool {
    let (tag, is_element) = {
        let b = node.borrow();
        (b.tag_name_lower(), b.is_element())
    };
    if !is_element {
        return false;
    }
    let Some(tag) = tag else { return true };
    if !tag.contains('-') {
        return true;
    }
    if UPGRADED.with(|u| u.borrow().contains(&(Rc::as_ptr(node) as usize))) {
        return true;
    }
    // Walk to the root; defined names are keyed by document.
    let mut current = node.clone();
    while let Some(p) = parent_node(&current) {
        current = p;
    }
    if !matches!(current.borrow().kind, NodeKind::Document) {
        return false;
    }
    let key = Rc::as_ptr(&current) as usize;
    DEFINED.with(|d| {
        d.borrow()
            .get(&key)
            .map(|names| names.contains(&tag))
            .unwrap_or(false)
    })
}
