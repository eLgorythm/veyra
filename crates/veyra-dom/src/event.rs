//! Minimal DOM event architecture (Milestone 1, extended in Milestone 7).
//!
//! Implemented: per-node listeners, capture phase, target phase,
//! bubble phase, `preventDefault`, `stopPropagation`, `once` listeners.
//! NOT implemented yet: `EventTarget` on `Document`/`Window`
//! in this crate (the JS walk owns those), `MutationObserver`.
//!
//! Dispatch order (DOM standard): capture listeners run top-down from
//! the document root to the target's parent; at the target, capture and
//! bubble listeners run in registration order; bubble listeners run
//! bottom-up from the target's parent to the root. `stopPropagation`
//! halts the walk immediately. JS-registered listeners are invoked by
//! `veyra-js` (which owns the JS function values); this module only
//! runs Rust-registered listeners — see `BoaRuntime::dispatch_event`
//! for the unified walk.

use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::node::{assigned_slot, parent_node, root_of, shadow_host, NodeRef};

static NEXT_LISTENER_ID: AtomicU64 = AtomicU64::new(1);

pub type ListenerId = u64;

/// A DOM event. Only the fields Milestones 1 and 7 need.
#[derive(Debug, Clone)]
pub struct Event {
    pub event_type: String,
    pub bubbles: bool,
    pub cancelable: bool,
    /// Crosses shadow boundaries (M180). `bubbling()` events
    /// (click-class) are composed; plain `new()` are not.
    pub composed: bool,
    pub default_prevented: bool,
    /// Set by `stopPropagation()` (M187: remaining listeners
    /// on the same object still run; later objects skipped).
    pub propagation_stopped: bool,
    /// M187: set by `stopImmediatePropagation()`; remaining
    /// listeners on the same object are skipped too.
    pub immediate_propagation_stopped: bool,
    pub target: Option<NodeRef>,
    pub current_target: Option<NodeRef>,
}

impl Event {
    pub fn new(event_type: &str) -> Self {
        Event {
            event_type: event_type.to_string(),
            bubbles: false,
            cancelable: false,
            composed: false,
            default_prevented: false,
            propagation_stopped: false,
            immediate_propagation_stopped: false,
            target: None,
            current_target: None,
        }
    }

    pub fn bubbling(event_type: &str) -> Self {
        let mut event = Self::new(event_type);
        event.bubbles = true;
        event.cancelable = true;
        event.composed = true;
        event
    }

    pub fn prevent_default(&mut self) {
        if self.cancelable {
            self.default_prevented = true;
        }
    }

    /// Halts the walk after the current object: remaining
    /// listeners on the same object still run (M187).
    pub fn stop_propagation(&mut self) {
        self.propagation_stopped = true;
    }

    /// M187: halts immediately, skipping remaining listeners
    /// on the same object too.
    pub fn stop_immediate_propagation(&mut self) {
        self.propagation_stopped = true;
        self.immediate_propagation_stopped = true;
    }
}

/// One registered listener. The callback receives the event by mutable
/// reference; it must not borrow the node it is attached to across the
/// call (callbacks run with the listener list cloned, not borrowed).
#[derive(Clone)]
pub struct EventListener {
    pub id: ListenerId,
    pub event_type: String,
    pub once: bool,
    /// True: runs in the capture phase (and at the target, in
    /// registration order with the bubble listeners).
    pub capture: bool,
    pub callback: Rc<dyn Fn(&mut Event)>,
}

impl std::fmt::Debug for EventListener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventListener")
            .field("id", &self.id)
            .field("event_type", &self.event_type)
            .field("once", &self.once)
            .field("capture", &self.capture)
            .finish()
    }
}

/// Register a listener on `node`; returns its id. Capture phase off
/// (bubble listener). See `add_event_listener_capture` for capture.
pub fn add_event_listener(
    node: &NodeRef,
    event_type: &str,
    once: bool,
    callback: Rc<dyn Fn(&mut Event)>,
) -> ListenerId {
    add_event_listener_capture(node, event_type, once, false, callback)
}

/// Register a listener on `node` with an explicit capture flag.
pub fn add_event_listener_capture(
    node: &NodeRef,
    event_type: &str,
    once: bool,
    capture: bool,
    callback: Rc<dyn Fn(&mut Event)>,
) -> ListenerId {
    let id = NEXT_LISTENER_ID.fetch_add(1, Ordering::Relaxed);
    node.borrow_mut().listeners.push(EventListener {
        id,
        event_type: event_type.to_string(),
        once,
        capture,
        callback,
    });
    id
}

/// Remove a listener by id. Returns false when the id was not present.
pub fn remove_event_listener(node: &NodeRef, id: ListenerId) -> bool {
    let mut borrowed = node.borrow_mut();
    let before = borrowed.listeners.len();
    borrowed.listeners.retain(|l| l.id != id);
    borrowed.listeners.len() != before
}

/// The event path of `target`, target first (M180 shadow-aware,
/// DOM "dispatch" path construction, Tier 1): a slotted light
/// child continues through its assigned slot into the shadow
/// tree; a shadow root continues to its host when the event is
/// composed — or when the target's own root is NOT that shadow
/// root (a slotted node's event still reaches the host).
/// Non-composed events from inside a shadow tree stop at that
/// tree's root. Shared by `dispatch_event` and the JS-aware
/// dispatch in `veyra-js` (which needs the same path).
pub fn propagation_path(target: &NodeRef, composed: bool) -> Vec<NodeRef> {
    let target_root = root_of(target, false);
    let mut path: Vec<NodeRef> = vec![target.clone()];
    let mut current = target.clone();
    loop {
        // Assigned slot wins over the tree parent (flattened
        // tree), except when current IS the slot's fallback
        // content parent chain — assigned_slot only fires for
        // light children of a host, so this is exact.
        let next = assigned_slot(&current)
            .filter(|slot| !std::rc::Rc::ptr_eq(slot, &current))
            .or_else(|| parent_node(&current))
            .or_else(|| {
                let host = shadow_host(&current)?;
                if composed || !std::rc::Rc::ptr_eq(&current, &target_root) {
                    Some(host)
                } else {
                    None
                }
            });
        match next {
            Some(parent) => {
                // Cycle guard: a pathological slot assignment
                // must never loop the walk.
                if path.iter().any(|n| std::rc::Rc::ptr_eq(n, &parent)) {
                    break;
                }
                path.push(parent.clone());
                current = parent;
            }
            None => break,
        }
    }
    path
}

/// Run the matching Rust listeners on one node for one phase.
/// `capture_phase` selects capture listeners; the target phase passes
/// `capture_phase = None` (both kinds, in registration order).
/// Returns false when propagation was stopped by a listener.
pub fn invoke_listeners(
    node: &NodeRef,
    event: &mut Event,
    capture_phase: Option<bool>,
) -> bool {
    // Clone the matching listeners so callbacks may mutate the tree.
    let listeners: Vec<EventListener> = node
        .borrow()
        .listeners
        .iter()
        .filter(|l| {
            l.event_type == event.event_type
                && match capture_phase {
                    Some(capture) => l.capture == capture,
                    None => true,
                }
        })
        .cloned()
        .collect();
    let mut once_ids: Vec<ListenerId> = Vec::new();
    for listener in &listeners {
        event.current_target = Some(node.clone());
        (listener.callback)(event);
        if listener.once {
            once_ids.push(listener.id);
        }
        if event.immediate_propagation_stopped {
            break;
        }
    }
    for id in once_ids {
        remove_event_listener(node, id);
    }
    !event.propagation_stopped
}

/// Dispatch `event` at `target`: capture phase (ancestors top-down,
/// capture listeners), target phase (all listeners, registration
/// order), then — when `event.bubbles` — bubble phase (ancestors
/// bottom-up, bubble listeners). Stops immediately when a listener
/// calls `stopPropagation()`.
///
/// Returns `false` when the event was cancelable and its default was
/// prevented, `true` otherwise (DOM `dispatchEvent` semantics).
pub fn dispatch_event(target: &NodeRef, mut event: Event) -> bool {
    event.target = Some(target.clone());
    let path = propagation_path(target, event.composed);
    let bubble_path: &[NodeRef] = if event.bubbles { &path[1..] } else { &[] };

    // Capture: root down to the target's parent.
    for node in path.iter().skip(1).rev() {
        if !invoke_listeners(node, &mut event, Some(true)) {
            event.current_target = None;
            return !(event.cancelable && event.default_prevented);
        }
    }
    // Target: capture and bubble listeners, registration order.
    if !invoke_listeners(target, &mut event, None) {
        event.current_target = None;
        return !(event.cancelable && event.default_prevented);
    }
    // Bubble: parent up to the root.
    for node in bubble_path {
        if !invoke_listeners(node, &mut event, Some(false)) {
            break;
        }
    }

    event.current_target = None;
    !(event.cancelable && event.default_prevented)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{append_child, Node};
    use std::cell::{Cell, RefCell};

    #[test]
    fn bubbles_to_parent_and_once_fires_once() {
        let parent = Node::element("div");
        let child = Node::element("button");
        append_child(&parent, child.clone()).unwrap();

        let hits = Rc::new(Cell::new(0));
        let hits_child = hits.clone();
        add_event_listener(
            &child,
            "click",
            false,
            Rc::new(move |_| hits_child.set(hits_child.get() + 1)),
        );
        let hits_parent = hits.clone();
        add_event_listener(
            &parent,
            "click",
            true,
            Rc::new(move |_| hits_parent.set(hits_parent.get() + 1)),
        );

        assert!(dispatch_event(&child, Event::bubbling("click")));
        assert_eq!(hits.get(), 2);
        assert!(dispatch_event(&child, Event::bubbling("click")));
        assert_eq!(hits.get(), 3); // only the child's listener fires again
    }

    #[test]
    fn prevent_default_is_reported() {
        let el = Node::element("a");
        add_event_listener(
            &el,
            "click",
            false,
            Rc::new(|e| e.prevent_default()),
        );
        assert!(!dispatch_event(&el, Event::bubbling("click")));
    }

    #[test]
    fn capture_runs_root_down_then_target_then_bubble() {
        let root = Node::document();
        let div = Node::element("div");
        let button = Node::element("button");
        append_child(&div, button.clone()).unwrap();
        append_child(&root, div.clone()).unwrap();

        let order = Rc::new(RefCell::new(Vec::<&'static str>::new()));
        let push = |order: &Rc<RefCell<Vec<&'static str>>>, label: &'static str| {
            let order = order.clone();
            Rc::new(move |_: &mut Event| order.borrow_mut().push(label))
        };
        add_event_listener_capture(
            &root,
            "click",
            false,
            true,
            push(&order, "root-capture"),
        );
        add_event_listener_capture(
            &div,
            "click",
            false,
            true,
            push(&order, "div-capture"),
        );
        add_event_listener(
            &button,
            "click",
            false,
            push(&order, "button-target"),
        );
        add_event_listener(
            &div,
            "click",
            false,
            push(&order, "div-bubble"),
        );
        add_event_listener(
            &root,
            "click",
            false,
            push(&order, "root-bubble"),
        );

        assert!(dispatch_event(&button, Event::bubbling("click")));
        assert_eq!(
            *order.borrow(),
            ["root-capture", "div-capture", "button-target", "div-bubble", "root-bubble"]
        );
    }

    #[test]
    fn stop_propagation_halts_the_walk() {
        let root = Node::document();
        let div = Node::element("div");
        let button = Node::element("button");
        append_child(&div, button.clone()).unwrap();
        append_child(&root, div.clone()).unwrap();

        let hits = Rc::new(Cell::new(0));
        let hits_cap = hits.clone();
        add_event_listener_capture(
            &root,
            "click",
            false,
            true,
            Rc::new(move |e| {
                hits_cap.set(hits_cap.get() + 1);
                e.stop_propagation();
            }),
        );
        let hits_target = hits.clone();
        add_event_listener(
            &button,
            "click",
            false,
            Rc::new(move |_| hits_target.set(hits_target.get() + 1)),
        );

        assert!(dispatch_event(&button, Event::bubbling("click")));
        assert_eq!(hits.get(), 1); // only the root capture listener ran
    }

    #[test]
    fn non_bubbling_event_skips_bubble_but_keeps_capture() {
        let root = Node::document();
        let button = Node::element("button");
        append_child(&root, button.clone()).unwrap();

        let order = Rc::new(RefCell::new(Vec::<&'static str>::new()));
        let push = |order: &Rc<RefCell<Vec<&'static str>>>, label: &'static str| {
            let order = order.clone();
            Rc::new(move |_: &mut Event| order.borrow_mut().push(label))
        };
        add_event_listener_capture(
            &root,
            "click",
            false,
            true,
            push(&order, "root-capture"),
        );
        add_event_listener(
            &root,
            "click",
            false,
            push(&order, "root-bubble"),
        );
        add_event_listener(
            &button,
            "click",
            false,
            push(&order, "button-target"),
        );

        assert!(dispatch_event(&button, Event::new("click")));
        assert_eq!(*order.borrow(), ["root-capture", "button-target"]);
    }
}
