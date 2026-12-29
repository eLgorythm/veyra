//! Unified event dispatch: JS listeners (from `HostState`) + Rust
//! listeners (from `veyra-dom`), in DOM order: capture → target →
//! bubble. `stopPropagation` / `preventDefault` are shared through
//! one `EventState` (JS side) mirrored into the `veyra-dom` `Event`
//! (Rust side) at each step.
//!
//! Order per node and phase: JS listeners first, then Rust
//! listeners. Registration order is NOT preserved across the two
//! stores — a JS listener registered after a Rust listener on the
//! same node still runs first. Documented limitation; within each
//! store the order is exact. (`veyra-dom`'s own `dispatch_event`
//! still runs Rust-only dispatch for the no-`js` build.)
//!
//! Listeners added during a dispatch do not run in that dispatch
//! (the per-node listener list is snapshotted before invoking).
//! A listener that throws records a script error and does not stop
//! the remaining listeners.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::builtins::JsFunction;
use boa_engine::{js_string, Context, JsObject, JsValue as BoaValue, Source};
use veyra_dom::{get_elements_by_tag_name, invoke_listeners, propagation_path, Event, NodeRef};

use crate::bindings::{
    call_listener_callback, delete_from_refs, get_from_refs, is_live_on_handler, js_str,
    next_ref_id,
    remove_live_on_handler, remove_live_window_on_handler, store_in_refs, wrap_event,
    wrap_error_event_with_values, wrap_node, ErrorReport, EventState, EVENT_HANDLER_NAMES,
};
use crate::runtime::{
    boa_error_to_js, BoaRuntime, HostState, InlineHandlerState, JsError, ListenerEntry,
};

/// The Window-reflecting body element event handler set (M119,
/// WHATWG HTML §8.1.8.1 "Window-reflecting body element event
/// handler set" + "WindowEventHandlers-only" set, verified from
/// the live standard 2026-11-22): the `<body>` / `<frameset>`
/// element's `on<type>` content attribute — and its `on<type>`
/// IDL accessor — for one of these 24 bare type names does NOT
/// live on the element. It IS the window's handler: getter,
/// setter, and sync all target the window slot
/// (`window_listeners` / `window_on_handlers` /
/// `window_inline_handlers`). The 6 reflecting names
/// (`onblur onerror onfocus onload onresize onscroll`) are the
/// ones a body element exposes; the 18 Window-only names
/// (`onafterprint` … `onunload`) are window handlers that a
/// body element also reflects. Every other `on*` name stays a
/// plain element handler. `load` is the one the M110 bridge got
/// wrong (double-fire + `this` = body); the other 23 ride the
/// same mechanism because the spec's rule is name-based, not
/// load-specific — a body `onhashchange` attribute, for
/// example, is the window's `onhashchange`, and now fires when
/// the window `hashchange` dispatches.
pub(crate) const WINDOW_REFLECTING: [&str; 24] = [
    // Window-reflecting body element event handler set.
    "blur", "error", "focus", "load", "resize", "scroll",
    // WindowEventHandlers-only set (also reflected by body).
    "afterprint", "beforeprint", "beforeunload", "hashchange", "languagechange", "message",
    "messageerror", "offline", "online", "pageswap", "pagehide", "pagereveal", "pageshow",
    "popstate", "rejectionhandled", "storage", "unhandledrejection", "unload",
];

/// True when `node` is a `<body>` / `<frameset>` element and
/// `event_type` is one of the 24 window-reflecting names (M119):
/// the node's `on<type>` is the WINDOW's handler.
pub(crate) fn is_window_reflecting_target(node: &NodeRef, event_type: &str) -> bool {
    if !WINDOW_REFLECTING.contains(&event_type) {
        return false;
    }
    matches!(
        node.borrow().tag_name_lower().as_deref(),
        Some("body") | Some("frameset")
    )
}

/// The document's `<body>` element, else its `<frameset>` — the
/// element whose window-reflecting `on*` attributes target the
/// window slot (M119). `None` when the document has neither
/// (e.g. a bare document fragment).
pub(crate) fn body_element(state: &Rc<RefCell<HostState>>) -> Option<NodeRef> {
    let root = state.borrow().shared.borrow().document_root.clone();
    get_elements_by_tag_name(&root, "body")
        .into_iter()
        .next()
        .or_else(|| {
            get_elements_by_tag_name(&root, "frameset")
                .into_iter()
                .next()
        })
}

/// The merged-walk peer for one dispatch (M121): the MAIN runtime
/// + its event wrapper, or `None` when this realm has no peer
/// (document realm, workers, load-local delivery — see
/// `merged_peer_for`). The wrapper is a DIFFERENT JS object from
/// the sandbox's event — two realms, two globals — but wraps the
/// SAME `EventState`, so a main listener's `stopPropagation` /
/// `preventDefault` lands in the state the sandbox walk reads
/// after every phase, and `event.target` is the same node in both
/// realms (only the wrapper object identity differs — exactly as
/// `dispatchEvent` return values already differ by realm today).
/// The `Rc` is cloned at walk start; the peer itself is borrowed
/// per phase only (see `run_phase_merged_main`), never for a whole
/// walk.
struct MergedPeer {
    peer: Rc<RefCell<BoaRuntime>>,
    event_obj: JsObject,
}

/// Build the merged-walk peer for this dispatch, if this realm has
/// one: a sandbox realm's `HostState.merged_peer` is the tab's main
/// runtime (set by the engine at sandbox creation). The main event
/// wrapper is created once here, against the shared `EventState`,
/// while the peer is borrowed briefly; the borrow ends before the
/// walk runs, so the walk's phases can borrow the peer one at a
/// time. `None` for the document realm (no peer — its walk runs its
/// own listeners only) and for workers (no DOM, no peer).
fn merged_peer_for(
    state: &Rc<RefCell<HostState>>,
    event_state: &Rc<RefCell<EventState>>,
) -> Option<MergedPeer> {
    if state.borrow().suppress_merged_peer {
        return None;
    }
    let peer = state.borrow().merged_peer.clone()?;
    let event_obj = peer
        .borrow_mut()
        .with_live(|peer_ctx, peer_state| wrap_event(event_state.clone(), peer_ctx, peer_state));
    Some(MergedPeer { peer, event_obj })
}

/// Drain the merged peer's staging at the end of a sandbox walk
/// (M121): a main listener's `console.log` / throw during the
/// merge must surface in the same command — the sandbox walk's
/// own `drain_staging` only drains the sandbox runtime. No-op
/// when there is no peer (document-realm walks).
fn drain_merged_peer(merged: &Option<MergedPeer>) {
    if let Some(merged) = merged {
        merged.peer.borrow_mut().drain_staging();
    }
}

/// M187: DOM eventPhase for a walk phase selector.
fn phase_value(phase: Option<bool>) -> u8 {
    match phase {
        Some(true) => 1,
        None => 2,
        Some(false) => 3,
    }
}

/// Run the MAIN realm's JS listeners for one node+phase inside a
/// sandbox walk (M121) — the merged walk's second half. Order (a),
/// sandbox-first per node/phase: the sandbox realm's own listeners
/// for this (node, phase) run FIRST (in `run_phase`), then the main
/// realm's. Rationale: the dispatch originates in the sandbox, so
/// its own listeners keep their existing synchronous behavior
/// exactly, and the coarse order matches the drain era (sandbox
/// walk first, main replay second), interleaved per phase instead
/// of per walk. The spec's single-registry registration order is
/// unobservable without a shared listener registry (named
/// follow-up); this order is Veyra-defined and the M121 gate
/// asserts THIS order, not "some order".
///
/// The feedback channel is the SHARED `EventState`: the main
/// phase runs against the main wrapper of the same state, so a
/// main listener's `stopPropagation` is visible to the sandbox
/// walk before the next entry/phase, and its `preventDefault`
/// flips the walk's return value (`finish`) and the click default
/// action (which consults that return exactly once).
///
/// `sync_inline_handler_for_dispatch` runs here against the MAIN
/// realm, so a content-attribute inline handler compiles and runs
/// in main at this node+phase — exactly where the drain replay
/// used to run it, now synchronous. (The sandbox phase still skips
/// its own getter-compiled inline entry: running it there would
/// run the handler against the sandbox global AND double-fire
/// with main's.) Rust listeners are NOT invoked here: they already
/// ran in the sandbox phase for this node+phase, and running them
/// twice would double-fire. A `once` main listener is removed
/// from the main list exactly once, here.
///
/// The peer is borrowed for this phase only. A main listener's
/// nested dispatch runs in the main realm (no peer — no borrow);
/// a sandbox listener's nested dispatch runs while the peer is
/// unborrowed, between phases. Returns false when propagation
/// was stopped (by either realm — the state is shared).
fn run_phase_merged_main(
    merged: &MergedPeer,
    node: &NodeRef,
    event_state: &Rc<RefCell<EventState>>,
    phase: Option<bool>,
) -> bool {
    let event_type = event_state.borrow().event_type.clone();
    let mut keep_going = true;
    merged.peer.borrow_mut().with_live(|peer_ctx, peer_state| {
        {
            let mut borrowed = event_state.borrow_mut();
            borrowed.current_target = Some(node.clone());
            borrowed.current_target_is_window = false;
            borrowed.event_phase = phase_value(phase);
        }
        // Compile the content-attribute inline handler in main
        // (document realm) — the sandbox phase's sync is a no-op,
        // and the sandbox's own getter-compiled entry stays
        // skipped there.
        sync_inline_handler_for_dispatch(peer_ctx, peer_state, node, &event_type);
        // --- Main JS listeners (snapshot; later additions don't
        // run now). No inline skip: this IS the document realm.
        let ptr = Rc::as_ptr(node) as *const () as usize;
        let entries: Vec<ListenerEntry> = {
            let borrowed = peer_state.borrow();
            match borrowed.listeners.get(&(ptr, event_type.clone())) {
                Some(list) => list
                    .iter()
                    .filter(|e| match phase {
                        Some(capture) => e.capture == capture,
                        None => true,
                    })
                    .cloned()
                    .collect(),
                None => Vec::new(),
            }
        };
        let mut once_fired: Vec<u64> = Vec::new();
        for entry in &entries {
            if event_state.borrow().immediate_propagation_stopped {
                break;
            }
            let this = BoaValue::from(wrap_node(node, peer_ctx, peer_state));
            match call_listener_callback(
                peer_ctx,
                peer_state,
                entry,
                event_state,
                &this,
                &[BoaValue::from(merged.event_obj.clone())],
            ) {
                Ok(_) => {}
                Err((err, thrown)) => {
                    record_and_report_callback_error(peer_ctx, peer_state, err, thrown)
                }
            }
            if entry.once {
                once_fired.push(entry.ref_id);
            }
        }
        if !once_fired.is_empty() {
            if let Some(list) = peer_state
                .borrow_mut()
                .listeners
                .get_mut(&(ptr, event_type.clone()))
            {
                list.retain(|e| !once_fired.contains(&e.ref_id));
            }
            for id in &once_fired {
                delete_from_refs(peer_state, &format!("__cb_{id}"), peer_ctx);
            }
        }
        keep_going = !event_state.borrow().propagation_stopped;
    });
    keep_going
}

/// Run the MAIN realm's window JS listeners for one phase inside
/// a sandbox window walk (M121) — the window half of
/// `run_phase_merged_main`. Same sandbox-first order, same shared
/// `EventState` feedback. `sync_body_window_handler` runs here in
/// main (the sandbox phase's sync is a no-op): the body's
/// `on<type>` attribute for a window-reflecting name IS the
/// window's handler, so it must be synced before snapshotting —
/// exactly as a main-realm window dispatch does. No Rust
/// listeners exist on the window. Returns false when propagation
/// was stopped.
fn run_window_phase_merged_main(
    merged: &MergedPeer,
    event_state: &Rc<RefCell<EventState>>,
    phase: Option<bool>,
) -> bool {
    let event_type = event_state.borrow().event_type.clone();
    let mut keep_going = true;
    merged.peer.borrow_mut().with_live(|peer_ctx, peer_state| {
        {
            let mut borrowed = event_state.borrow_mut();
            borrowed.current_target = None;
            borrowed.current_target_is_window = true;
            borrowed.event_phase = phase_value(phase);
        }
        sync_body_window_handler(peer_ctx, peer_state, &event_type);
        let entries: Vec<ListenerEntry> = {
            let borrowed = peer_state.borrow();
            match borrowed.window_listeners.get(&event_type) {
                Some(list) => list
                    .iter()
                    .filter(|e| match phase {
                        Some(capture) => e.capture == capture,
                        None => true,
                    })
                    .cloned()
                    .collect(),
                None => Vec::new(),
            }
        };
        let mut once_fired: Vec<u64> = Vec::new();
        let this = BoaValue::from(peer_ctx.global_object());
        for entry in &entries {
            if event_state.borrow().immediate_propagation_stopped {
                break;
            }
            match call_listener_callback(
                peer_ctx,
                peer_state,
                entry,
                event_state,
                &this,
                &[BoaValue::from(merged.event_obj.clone())],
            ) {
                Ok(_) => {}
                Err((err, thrown)) => {
                    record_and_report_callback_error(peer_ctx, peer_state, err, thrown)
                }
            }
            if entry.once {
                once_fired.push(entry.ref_id);
            }
        }
        if !once_fired.is_empty() {
            if let Some(list) = peer_state
                .borrow_mut()
                .window_listeners
                .get_mut(&event_type)
            {
                list.retain(|e| !once_fired.contains(&e.ref_id));
            }
            for id in &once_fired {
                delete_from_refs(peer_state, &format!("__cb_{id}"), peer_ctx);
            }
        }
        keep_going = !event_state.borrow().propagation_stopped;
    });
    keep_going
}

/// Dispatch `event_type` at `target` through the JS-aware walk.
/// Returns `false` when the event was cancelable and its default was
/// prevented (DOM `dispatchEvent` semantics).
///
/// Window (M24) runs at both ends of the path, per spec: window
/// capture listeners FIRST (before the root's capture), window
/// bubble listeners LAST (after the root's bubble, only when the
/// event bubbles). Window is not a node, so it is not part of
/// `propagation_path` — the phases are added here, in `events.rs`,
/// and `veyra-dom` is untouched.
///
/// M121: when this dispatch runs in a sandbox realm, the walk is
/// MERGED — at each node/phase the main realm's listeners for
/// that (node, type, phase) run in the same walk, right after the
/// sandbox realm's own (sandbox-first order), against a main-realm
/// wrapper of the shared `EventState`. A main listener's
/// `stopPropagation` stops the sandbox walk mid-walk; its
/// `preventDefault` flips this return value and suppresses the
/// click default action exactly once. The deferred drain
/// (M111–M113) is deleted: every dispatch path that queued is
/// covered by the merge (see eval §3.2).
pub(crate) fn dispatch_js_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    target: &NodeRef,
    event_type: &str,
    bubbles: bool,
    cancelable: bool,
) -> bool {
    dispatch_js_event_trusted(ctx, state, target, event_type, bubbles, cancelable, true)
}

/// M267: script-initiated dispatch (`element.click()`, label
/// synthetic click from a script click) is untrusted per spec.
pub(crate) fn dispatch_js_event_untrusted(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    target: &NodeRef,
    event_type: &str,
    bubbles: bool,
    cancelable: bool,
) -> bool {
    dispatch_js_event_trusted(ctx, state, target, event_type, bubbles, cancelable, false)
}

fn dispatch_js_event_trusted(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    target: &NodeRef,
    event_type: &str,
    bubbles: bool,
    cancelable: bool,
    trusted: bool,
) -> bool {
    // M121: no drain queue anymore — a sandbox dispatch via this
    // fresh-event path (`.click()`, focus/blur, change/input,
    // engine input) runs the main realm's listeners synchronously
    // inside the merged walk (`run_propagation_walk`), so there
    // is nothing left to defer. Before M112 this path never
    // queued at all (TEST_RESULTS.md §8 Finding 1); the merge
    // covers it the same way it covers `dispatchEvent()`.
    // Fresh UI events (click/focus/input/change/…) are
    // composed in the spec — they cross shadow boundaries
    // (M180).
    let event_state = Rc::new(RefCell::new(EventState::new(
        event_type.to_string(),
        bubbles,
        cancelable,
        true,
    )));
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.target = Some(target.clone());
        borrowed.is_trusted = trusted;
        // M187: composedPath() gates on `dispatching`; the
        // fresh-event path never set it, so plain-tree
        // composedPath was [] (re-run 7 pin 1).
        borrowed.dispatching = true;
    }
    let event_obj = wrap_event(event_state.clone(), ctx, state);
    run_propagation_walk(ctx, state, target, &event_state, &event_obj)
}

/// Dispatch an already-constructed event AT a node
/// (`Node.prototype.dispatchEvent`, M28): the full walk with this
/// node as target. The caller validated the event and that it is
/// not already dispatching. Returns `false` when the event was
/// cancelable and its default was prevented. `dispatching` is set
/// here and cleared by `finish` on every exit path of the walk,
/// so the same event can be dispatched again afterwards.
pub(crate) fn dispatch_event_at_node(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    target: &NodeRef,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
) -> bool {
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.dispatching = true;
        borrowed.target = Some(target.clone());
        borrowed.target_is_window = false;
        borrowed.propagation_stopped = false;
        borrowed.immediate_propagation_stopped = false;
    }
    // M121: no drain queue anymore. A dispatch from a sandbox realm
    // runs the main realm's listeners synchronously inside the merged
    // walk below (`run_propagation_walk`): a main handler's
    // `stopPropagation` stops this walk mid-walk and its
    // `preventDefault` flips this return value (via the shared
    // `EventState`) — and the click default action, which the caller
    // runs when this returns `true`, is suppressed exactly once.
    // The sandbox walk still runs the sandbox's OWN listeners
    // synchronously; it just must not compile or run the document's
    // inline handlers (see `sync_inline_handler_for_dispatch`) —
    // the merged main phase owns those now.
    run_propagation_walk(ctx, state, target, event_state, event_obj)
}

/// The ONE propagation walk (M28 refactor): window capture → node
/// capture (root down to the target's parent) → target (capture +
/// bubble, registration order) → bubble (parent up to the root,
/// only when the event bubbles) → window bubble last (only when
/// the event bubbles). Shared by `dispatch_js_event` (fresh
/// event) and `dispatch_event_at_node` (already-constructed
/// event) — there is no second copy of this loop. Every exit goes
/// through `finish`, which clears `dispatching`.
///
/// M121: the walk builds the merged peer once (`merged_peer_for`)
/// and drains the peer's staging at the end (single exit, so the
/// drain runs on every return path including the early
/// `stopPropagation` exits) — see `run_propagation_walk_inner`.
/// M241: `window.event` — the event being dispatched, for
/// the duration of the walk; nested dispatches save/restore
/// the outer event. Outside dispatch the ref is absent and
/// the getter reads `undefined` (spec).
fn with_current_event<R>(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_obj: &JsObject,
    f: impl FnOnce(&mut Context) -> R,
) -> R {
    let previous = get_from_refs(state, "__current_event", ctx);
    store_in_refs(
        state,
        "__current_event",
        BoaValue::from(event_obj.clone()),
        ctx,
    );
    let result = f(ctx);
    match previous {
        Some(previous) => store_in_refs(state, "__current_event", previous, ctx),
        None => delete_from_refs(state, "__current_event", ctx),
    }
    result
}

fn run_propagation_walk(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    target: &NodeRef,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
) -> bool {
    let merged = merged_peer_for(state, event_state);
    let result = with_current_event(ctx, state, event_obj, |ctx| {
        run_propagation_walk_inner(ctx, state, target, event_state, event_obj, &merged)
    });
    drain_merged_peer(&merged);
    result
}

fn run_propagation_walk_inner(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    target: &NodeRef,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
    merged: &Option<MergedPeer>,
) -> bool {
    let bubbles = event_state.borrow().bubbles;
    let composed = event_state.borrow().composed;
    let path = propagation_path(target, composed);
    // M180: record the path for `composedPath()`; the window
    // participates only when the path reaches the document —
    // a non-composed event inside a shadow tree never sees
    // window listeners.
    let reaches_window = path
        .last()
        .map(|top| matches!(top.borrow().kind, veyra_dom::NodeKind::Document))
        .unwrap_or(false);
    let shadow_truncated = path
        .last()
        .map(|top| top.borrow().is_shadow_root())
        .unwrap_or(false);
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.path = path.clone();
        borrowed.path_includes_window = reaches_window;
    }

    // M24: window capture first — before the root's capture.
    if !shadow_truncated
        && !run_window_phase(ctx, state, event_state, event_obj, Some(true), merged)
    {
        return finish(event_state);
    }
    // Capture: root down to the target's parent.
    for node in path.iter().skip(1).rev() {
        if !run_phase(ctx, state, node, event_state, event_obj, Some(true), merged) {
            return finish(event_state);
        }
    }
    // Target: capture and bubble listeners, registration order.
    if !run_phase(ctx, state, target, event_state, event_obj, None, merged) {
        return finish(event_state);
    }
    // Bubble: parent up to the root.
    if bubbles {
        for node in path.iter().skip(1) {
            if !run_phase(ctx, state, node, event_state, event_obj, Some(false), merged) {
                break;
            }
        }
    }
    // M24: window bubble last — after the root's bubble.
    if bubbles && !shadow_truncated && !event_state.borrow().propagation_stopped {
        let _ = run_window_phase(ctx, state, event_state, event_obj, Some(false), merged);
    }
    finish(event_state)
}

/// Dispatch an already-constructed event AT the window
/// (`window.dispatchEvent`, M24): target phase only — all window
/// listeners for the type run in registration order, capture and
/// bubble together. The caller validated the event and that it is
/// not already dispatching. Returns `false` when the event was
/// cancelable and its default was prevented.
pub(crate) fn dispatch_event_at_window(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
) -> bool {
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.dispatching = true;
        borrowed.target = None;
        borrowed.target_is_window = true;
        borrowed.propagation_stopped = false;
        borrowed.immediate_propagation_stopped = false;
        borrowed.path.clear();
        borrowed.path_includes_window = false;
    }
    // M119: sync the body's `on<type>` attribute for THIS event
    // type into the window slot BEFORE the snapshot — the
    // attribute is the window's handler, so a window dispatch
    // must see it (scriptless pages, attribute changes after
    // `run_scripts`). Document-realm only (the sync is a no-op
    // in a sandbox walk); a no-op when the attribute is
    // unchanged, so an IDL-set handler is never clobbered.
    {
        let event_type = event_state.borrow().event_type.clone();
        sync_body_window_handler(ctx, state, &event_type);
    }
    // M121: no drain queue anymore — a window dispatch from a
    // sandbox realm runs the main realm's window listeners
    // synchronously inside the merged window walk below (same
    // sandbox-first order, same shared-`EventState` feedback as
    // the node walk). Engine-driven window dispatches (popstate
    // / hashchange / load / DCL) run on the main runtime only,
    // so they have no peer and are unchanged.
    let merged = merged_peer_for(state, event_state);
    with_current_event(ctx, state, event_obj, |ctx| {
        let _ = run_window_phase(ctx, state, event_state, event_obj, None, &merged);
    });
    drain_merged_peer(&merged);
    // `finish` clears `dispatching` (single place, M28).
    finish(event_state)
}

/// Window dispatch WITHOUT queueing a drain entry (M119): the
/// engine-driven `load` delivery into a sandbox realm
/// (`BoaRuntime::dispatch_load_in_sandbox`). The sandbox's own
/// window listeners run here, against the sandbox global; the
/// drain must NOT replay this in main (the main `load` already
/// ran). No body-attribute sync either — the body's attribute
/// belongs to the document realm, never to a sandbox. Any other
/// caller that wants the drain must use
/// `dispatch_event_at_window`.
/// M121: also WITHOUT merging — the main `load` already ran in
/// main; merging would double-fire the main realm's `load`
/// listeners. `&None` is the explicit no-peer marker.
pub(crate) fn dispatch_event_at_window_local(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
) -> bool {
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.dispatching = true;
        borrowed.target = None;
        borrowed.target_is_window = true;
        borrowed.propagation_stopped = false;
        borrowed.immediate_propagation_stopped = false;
        borrowed.path.clear();
        borrowed.path_includes_window = false;
    }
    with_current_event(ctx, state, event_obj, |ctx| {
        let _ = run_window_phase(ctx, state, event_state, event_obj, None, &None);
    });
    // `finish` clears `dispatching` (single place, M28).
    finish(event_state)
}

/// Report an uncaught page-script error as a window `error`
/// event (M128, WHATWG HTML §8.1.4.6 "report an exception"):
/// fire a cancelable `error` `ErrorEvent` at the global, call
/// the live `window.onerror` entry with five arguments
/// `(message, source, lineno, colno, error)`, and fire `error`
/// listeners with the same event object (M175: the five values
/// are `ErrorEvent` IDL attributes now, not ordinary data
/// properties — `event instanceof ErrorEvent === true`).
/// Behavior preserved from M128: `cancelable` true, the
/// 5-argument `window.onerror(message, source, lineno, colno,
/// error)` call shape unchanged, `return true` cancels the
/// event (observable as `defaultPrevented`), the
/// `in_error_reporting_mode` re-entrancy guard unchanged, the
/// throw position parsed from Boa's message frame-first.
///
/// `thrown` is the thrown JS value when one exists, else `None`
/// → the 5th argument (and the `error` attribute) is
/// `undefined`. `lineno`/`colno` are 1-based from
/// `err.line`/`err.column` (parsed out of the Boa message by
/// `boa_error_to_js` / `run_module`), falling back to 0.
///
/// The source is the script's own URL when `err.filename` names
/// a real one (an external script or module), else the document
/// URL — the mirror of M96's `exception_url`
/// (`veyra-devtools/src/protocol.rs`); `"<devtools>"` and
/// `"script:N"` (inline scripts) are not URLs and never leak
/// into the event.
///
/// Only the current runtime's window listeners run
/// (`dispatch_event_at_window_local` — no merged-peer walk, no
/// body sync beyond the explicit `sync_body_window_handler`
/// below, which is a no-op in a sandbox walk). A `<body
/// onerror="...">` inline handler is compiled into the window
/// slot first (`"error"` is in `WINDOW_REFLECTING`), so it runs
/// in registration order like the IDL handler.
pub(crate) fn call_window_onerror(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    err: &JsError,
    thrown: Option<BoaValue>,
) {
    let doc_url = state
        .borrow()
        .shared
        .borrow()
        .document_url
        .clone()
        .unwrap_or_default();
    let filename = match err.filename.as_deref() {
        Some(f) if f.starts_with("data:") || f.contains("://") => f.to_string(),
        _ => doc_url,
    };
    let lineno = err.line.unwrap_or(0);
    let colno = err.column.unwrap_or(0);
    // M175: the `ErrorEvent` message (and the 5-argument
    // `onerror` first argument) is the BARE message of the
    // thrown value (WHATWG HTML §8.1.4.6) — never Boa's
    // formatted `JsError` display (`Name: message
    // (file:line:col)\n at ...`), which is what `script_errors`
    // records for automation. A native engine error has no
    // thrown JS value (`thrown` is `None`) and falls back to
    // the recorded display string.
    let message = match &thrown {
        Some(v) => exception_message(ctx, v),
        None => err.message.clone(),
    };
    let error_value = thrown.unwrap_or_else(BoaValue::undefined);
    dispatch_error_event(
        ctx,
        state,
        &message,
        &filename,
        lineno,
        colno,
        error_value,
    );
}

/// Record one uncaught callback throw and report it at the
/// window (M176, chain item 20 — HTML §8.1.4.6 "report an
/// exception" for tasks, microtasks, and event handlers). The
/// ONE helper every record-and-continue caller uses: timers,
/// rAF, `queueMicrotask`, node/window/merged listener walks,
/// and the other stored-callback dispatchers (XHR / WebSocket /
/// IndexedDB / FileReader / AbortSignal / Worker-object /
/// IntersectionObserver / MutationObserver). The script error
/// is recorded EXACTLY ONCE (automation `pageerror` /
/// `exceptionDetails` unchanged — no double recording), then
/// the throw reports through `call_window_onerror` (real
/// `ErrorEvent`, `cancelable: true`, 5-argument `onerror` call,
/// `return true` cancels; the `in_error_reporting_mode` guard
/// in `dispatch_error_event` keeps a throwing `onerror` /
/// `error` listener from re-dispatching).
///
/// Worker realms record ONLY (plan D1): `report_worker_errors`
/// (engine-api) diffs the worker's `script_errors` after the
/// tick and surfaces each throw at the worker global exactly
/// once — dispatching in-worker here too would double-report.
/// Sandbox realms report at their own global (plan D4): the
/// realm the callback ran in owns the dispatch.
pub(crate) fn record_and_report_callback_error(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    err: JsError,
    thrown: Option<BoaValue>,
) {
    state.borrow_mut().errors_staging.push(err.clone());
    if state.borrow().worker_id.get().is_some() {
        return;
    }
    call_window_onerror(ctx, state, &err, thrown);
}

/// The bare message of a thrown JS value (M175, WHATWG HTML
/// §8.1.4.6 "report an exception"): an object with a string
/// `message` property contributes that string, anything else
/// contributes its string coercion. Shared by `window.onerror`
/// reporting and `window.reportError` — the `ErrorEvent`
/// `message` attribute is the bare message, never Boa's
/// formatted `JsError` display.
pub(crate) fn exception_message(ctx: &mut Context, value: &BoaValue) -> String {
    match value
        .as_object()
        .and_then(|o| o.get(js_string!("message"), ctx).ok())
    {
        Some(v) => match v.as_string() {
            Some(s) => s.to_std_string_lossy(),
            None => value
                .to_string(ctx)
                .map(|s| s.to_std_string_lossy())
                .unwrap_or_default(),
        },
        None => value
            .to_string(ctx)
            .map(|s| s.to_std_string_lossy())
            .unwrap_or_default(),
    }
}

/// Dispatch one `error` event at the window (M175): the shared
/// core of `call_window_onerror` and `window.reportError`.
/// Builds a real `ErrorEvent` carrying the five values as IDL
/// attributes, stores the same five values in
/// `EventState.error_report` (so `run_window_phase` can make
/// the 5-argument `window.onerror` call), and dispatches at
/// the window.
///
/// Owns the `in error reporting mode` guard (`HostState`): a
/// dispatch already in progress returns immediately, the flag
/// is set for the duration of the dispatch and cleared on
/// every exit — this is the spec's own answer to infinite
/// regress (a throwing `onerror` handler records a script
/// error via the `run_window_phase` rule but must NOT
/// re-dispatch).
pub(crate) fn dispatch_error_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    message: &str,
    filename: &str,
    lineno: u32,
    colno: u32,
    error: BoaValue,
) {
    if state.borrow().in_error_reporting_mode {
        return;
    }
    state.borrow_mut().in_error_reporting_mode = true;
    let event_state = Rc::new(RefCell::new(EventState::new(
        "error".to_string(),
        false,
        true, // cancelable (spec §8.1.4.6)
        false,
    )));
    event_state.borrow_mut().is_trusted = true;
    event_state.borrow_mut().error_report = Some(ErrorReport {
        message: message.to_string(),
        filename: filename.to_string(),
        lineno,
        colno,
        error: error.clone(),
    });
    let event_obj = wrap_error_event_with_values(
        event_state.clone(),
        message.to_string(),
        filename.to_string(),
        lineno,
        colno,
        error,
        ctx,
        state,
    );
    sync_body_window_handler(ctx, state, "error");
    let _ = dispatch_event_at_window_local(ctx, state, &event_state, &event_obj);
    state.borrow_mut().in_error_reporting_mode = false;
}

/// Extract `(filename, lineno, colno)` from a thrown value's
/// `stack` string (M194, issue 110): Boa frames read
/// `    at <fn> (file:line:col)`. The FIRST frame is the
/// creation site. A filename that is not a URL (`script:1`,
/// `js-eval`, `<devtools>`) never leaks — the caller falls
/// back to the document URL, keeping the parsed position.
fn stack_position(ctx: &mut Context, value: &BoaValue) -> Option<(Option<String>, u32, u32)> {
    let stack = value
        .as_object()?
        .get(js_string!("stack"), ctx)
        .ok()?
        .as_string()?
        .to_std_string_lossy();
    let frame = stack.lines().find(|l| l.contains('('))?;
    let inside = frame.rsplit('(').next()?.trim_end_matches(')');
    let mut parts = inside.rsplitn(3, ':');
    let col: u32 = parts.next()?.parse().ok()?;
    let line: u32 = parts.next()?.parse().ok()?;
    let file = parts.next()?.to_string();
    let url = if file.contains("://") || file.starts_with("data:") {
        Some(file)
    } else {
        None
    };
    Some((url, line, col))
}

/// `window.reportError(e)` (M175, HTML §8.1.4.6): report an
/// exception `e` for this global — fire the `error` event
/// through the same path as an uncaught throw. The message is
/// the exception's `message` when it is a string, else the
/// string coercion of the value; the `error` attribute is the
/// value itself. M194 (issue 110): when `e` carries a Boa
/// `stack`, the filename/line/col come from its first frame
/// (an external script's URL is reported as itself); without
/// one the filename is the document URL and positions are 0.
pub(crate) fn report_error_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    arg: BoaValue,
) {
    let message = exception_message(ctx, &arg);
    if state.borrow().worker_id.get().is_some() {
        // M185: DedicatedWorkerGlobalScope.reportError — the
        // worker `onerror` is an EventHandler (one ErrorEvent
        // argument), not the window 5-argument form, so no
        // `error_report` is attached; cancelable per spec.
        if state.borrow().in_error_reporting_mode {
            return;
        }
        state.borrow_mut().in_error_reporting_mode = true;
        let event_state = Rc::new(RefCell::new(EventState::new(
            "error".to_string(),
            false,
            true,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let (filename, lineno, colno) = match stack_position(ctx, &arg) {
            Some((url, line, col)) => (url.unwrap_or_default(), line, col),
            None => (String::new(), 0, 0),
        };
        let event_obj = wrap_error_event_with_values(
            event_state.clone(),
            message,
            filename,
            lineno,
            colno,
            arg,
            ctx,
            state,
        );
        let _ = dispatch_event_at_window_local(ctx, state, &event_state, &event_obj);
        state.borrow_mut().in_error_reporting_mode = false;
        return;
    }
    let doc_url = state
        .borrow()
        .shared
        .borrow()
        .document_url
        .clone()
        .unwrap_or_default();
    let (filename, lineno, colno) = match stack_position(ctx, &arg) {
        Some((url, line, col)) => (url.unwrap_or(doc_url), line, col),
        None => (doc_url, 0, 0),
    };
    dispatch_error_event(ctx, state, &message, &filename, lineno, colno, arg);
}

fn finish(event_state: &Rc<RefCell<EventState>>) -> bool {
    // `currentTarget` is null once the dispatch is over (spec);
    // `target` stays set (it is the target of the last dispatch).
    // `dispatching` is cleared here — every exit of the walk and
    // of `dispatch_event_at_window` goes through `finish`, so an
    // event can always be dispatched again afterwards (M28).
    let mut borrowed = event_state.borrow_mut();
    borrowed.current_target = None;
    borrowed.current_target_is_window = false;
    borrowed.dispatching = false;
    borrowed.event_phase = 0;
    borrowed.composed_path_target = None;
    // M180: `composedPath()` is empty outside dispatch.
    borrowed.path.clear();
    borrowed.path_includes_window = false;
    !(borrowed.cancelable && borrowed.default_prevented)
}

/// Run the window listeners for one phase. `phase` selects the
/// listeners: `Some(true)` capture, `Some(false)` bubble, `None`
/// target (all, registration order — `window.dispatchEvent`).
/// Returns false when propagation was stopped.
///
/// `this` for window listeners is the global object, and
/// `currentTarget` is the window for the duration of the phase.
///
/// M121: `merged` is the merged-walk peer (`None` for a
/// document-realm walk or the load-local delivery) — when
/// present, the main realm's window listeners for this phase run
/// right after this realm's own (sandbox-first order), before
/// this function returns.
fn run_window_phase(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
    phase: Option<bool>,
    merged: &Option<MergedPeer>,
) -> bool {
    let event_type = event_state.borrow().event_type.clone();
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.current_target = None;
        borrowed.current_target_is_window = true;
        borrowed.event_phase = phase_value(phase);
    }

    // --- JS listeners (snapshot; later additions don't run now) ---
    let entries: Vec<ListenerEntry> = {
        let borrowed = state.borrow();
        match borrowed.window_listeners.get(&event_type) {
            Some(list) => list
                .iter()
                .filter(|e| match phase {
                    Some(capture) => e.capture == capture,
                    None => true,
                })
                .cloned()
                .collect(),
            None => Vec::new(),
        }
    };
    let mut once_fired: Vec<u64> = Vec::new();
    let this = BoaValue::from(ctx.global_object());
    for entry in &entries {
        if event_state.borrow().immediate_propagation_stopped {
            break;
        }
        // M128: the `window.onerror` 5-arg call. When this
        // dispatch carries an error report AND we are in the
        // target phase at the window, the live `onerror` entry
        // (IDL or `<body onerror>` inline) is called with
        // `(message, filename, lineno, colno, error)` — the only
        // handler property that takes more than one argument
        // (MDN). Every other entry gets the event object. A
        // `true` return from the `onerror` entry cancels the
        // event (spec §8.1.4.6); listeners' return values never
        // cancel. (`is_live_on_handler` also matches node `on*`
        // entries, but this walk only ever sees `window_listeners`
        // entries, so here it means the window `onerror` entry.)
        let is_onerror_call = phase.is_none()
            && event_state.borrow().error_report.is_some()
            && is_live_on_handler(state, entry.ref_id);
        let args: Vec<BoaValue> = if is_onerror_call {
            let report = event_state.borrow().error_report.clone().unwrap();
            vec![
                js_str(&report.message),
                js_str(&report.filename),
                BoaValue::from(report.lineno as f64),
                BoaValue::from(report.colno as f64),
                report.error,
            ]
        } else {
            vec![BoaValue::from(event_obj.clone())]
        };
        match call_listener_callback(ctx, state, entry, event_state, &this, &args) {
            Ok(value) => {
                if is_onerror_call && value.as_boolean() == Some(true) {
                    event_state.borrow_mut().default_prevented = true;
                }
            }
            Err((err, thrown)) => {
                record_and_report_callback_error(ctx, state, err, thrown)
            }
        }
        if entry.once {
            once_fired.push(entry.ref_id);
        }
    }
    if !once_fired.is_empty() {
        if let Some(list) = state.borrow_mut().window_listeners.get_mut(&event_type) {
            list.retain(|e| !once_fired.contains(&e.ref_id));
        }
        for id in &once_fired {
            delete_from_refs(state, &format!("__cb_{id}"), ctx);
        }
    }

    // M121: merged walk — the main realm's window listeners for
    // this phase run in the same walk, right after this realm's
    // own. Skipped when propagation already stopped: the walk is
    // over, and the main phase would break on its first entry
    // anyway.
    if let Some(merged) = merged {
        if !event_state.borrow().immediate_propagation_stopped {
            if !run_window_phase_merged_main(merged, event_state, phase) {
                return false;
            }
        }
    }

    !event_state.borrow().propagation_stopped
}

/// The spec's form owner (M162: a thin delegate — the
/// single source of truth is `form::owner_form`, which
/// resolves the `form="id"` case as well as the ancestor
/// case; the inline-handler scope chain (M109) reads the
/// same owner, so a control associated via `form="id"` now
/// gets its form in the scope chain too).
fn form_owner(node: &NodeRef) -> Option<NodeRef> {
    crate::form::owner_form(node)
}

/// Compile an inline handler body (M106 Tier 1 scope, M109 Tier 2
/// scope chain): evaluate a function expression in the global scope
/// and store the function in `__veyra_refs`. Returns the ref id.
/// `this` at call time is the node wrapper and the event object is
/// the single argument — both supplied by `run_phase` via
/// `call_stored_callback`, so no new call path is needed. The
/// source is a function EXPRESSION (not `new Function`), so the
/// compile does not depend on the page's `Function` global. The
/// return value of the handler is ignored by the caller, like an
/// `addEventListener` handler's.
///
/// M109: the scope chain is captured at COMPILE time (the spec's
/// static model — WHATWG HTML §8.1.8.1 step 9): element → form
/// owner → document → global, innermost first. The three objects
/// are stashed in `__veyra_refs` under per-handler keys and bound
/// to `var` locals (named with the ref id, so no two handlers
/// share a name) BEFORE any `with` is entered, so a page expando
/// on the element/form/document cannot shadow the lookup (the
/// 2011 Chrome spoofing class). The form `with` is omitted
/// entirely when there is no form owner (`with (null)` throws a
/// TypeError at runtime). A compile failure drops the stashed
/// scope objects again, so a failed compile leaves nothing
/// behind in `__veyra_refs`.
fn compile_inline_handler(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    body: &str,
    window_targeted: bool,
) -> Result<u64, JsError> {
    // M119: a window-targeted handler compiles with NO scope
    // layers at all — spec §8.1.8.1 step 9, when the target is
    // the window, the element is null and the scope is the realm
    // global environment ONLY (no document / element / form
    // layers; the M109 chain is element handlers only). The
    // handler runs with `this` = the window because the window
    // walk passes the window as `this`, not because of the
    // source. `node` is unused in this branch (kept in the
    // signature so the one caller does not fork).
    if window_targeted {
        let ref_id = next_ref_id(state);
        let source = format!("(function(event){{\n{body}\n}})");
        let value = match ctx
            .eval(
                Source::from_bytes(source.as_str())
                    .with_path(std::path::Path::new("<inline-handler>")),
            )
            .map_err(|e| boa_error_to_js(&e, Some("<inline-handler>")))
        {
            Ok(v) => v,
            Err(e) => return Err(e),
        };
        let Some(obj) = value.as_object() else {
            return Err(JsError::new(
                "inline handler did not evaluate to a function",
            ));
        };
        if JsFunction::from_object(obj.clone()).is_none() {
            return Err(JsError::new(
                "inline handler did not evaluate to a function",
            ));
        }
        store_in_refs(state, &format!("__cb_{ref_id}"), BoaValue::from(obj), ctx);
        return Ok(ref_id);
    }
    // Resolve the scope objects FIRST (explicit scopes — the
    // M106 RefCell trap: no `borrow()` may be held across a
    // `wrap_node` / `store_in_refs` call, which borrow `state`
    // themselves).
    let element_obj = wrap_node(node, ctx, state);
    let doc_obj = {
        let root = state.borrow().shared.borrow().document_root.clone();
        wrap_node(&root, ctx, state)
    };
    let form_obj = form_owner(node).map(|f| wrap_node(&f, ctx, state));
    let has_form = form_obj.is_some();
    // Allocate the ref id BEFORE building the source: the stash
    // keys carry it, so the source can name them.
    let ref_id = next_ref_id(state);
    store_in_refs(
        state,
        &format!("__scope_el_{ref_id}"),
        BoaValue::from(element_obj),
        ctx,
    );
    store_in_refs(
        state,
        &format!("__scope_doc_{ref_id}"),
        BoaValue::from(doc_obj),
        ctx,
    );
    if let Some(form) = form_obj {
        store_in_refs(
            state,
            &format!("__scope_form_{ref_id}"),
            BoaValue::from(form),
            ctx,
        );
    }
    let source = if has_form {
        format!(
            "(function(event){{\nvar __veyra_scope_d_{ref_id} = __veyra_refs.__scope_doc_{ref_id};\nvar __veyra_scope_f_{ref_id} = __veyra_refs.__scope_form_{ref_id};\nvar __veyra_scope_e_{ref_id} = __veyra_refs.__scope_el_{ref_id};\nwith (__veyra_scope_d_{ref_id}) {{\nwith (__veyra_scope_f_{ref_id}) {{\nwith (__veyra_scope_e_{ref_id}) {{\n{body}\n}}\n}}\n}}\n}})"
        )
    } else {
        format!(
            "(function(event){{\nvar __veyra_scope_d_{ref_id} = __veyra_refs.__scope_doc_{ref_id};\nvar __veyra_scope_e_{ref_id} = __veyra_refs.__scope_el_{ref_id};\nwith (__veyra_scope_d_{ref_id}) {{\nwith (__veyra_scope_e_{ref_id}) {{\n{body}\n}}\n}}\n}})"
        )
    };
    let value = match ctx
        .eval(
            Source::from_bytes(source.as_str())
                .with_path(std::path::Path::new("<inline-handler>")),
        )
        .map_err(|e| boa_error_to_js(&e, Some("<inline-handler>")))
    {
        Ok(v) => v,
        Err(e) => {
            // The machine-generated wrapper failed (a Veyra bug,
            // not a page error): drop the stashed scope objects
            // so a failed compile leaves nothing behind.
            delete_from_refs(state, &format!("__scope_el_{ref_id}"), ctx);
            delete_from_refs(state, &format!("__scope_doc_{ref_id}"), ctx);
            delete_from_refs(state, &format!("__scope_form_{ref_id}"), ctx);
            return Err(e);
        }
    };
    let Some(obj) = value.as_object() else {
        return Err(JsError::new(
            "inline handler did not evaluate to a function",
        ));
    };
    if JsFunction::from_object(obj.clone()).is_none() {
        return Err(JsError::new(
            "inline handler did not evaluate to a function",
        ));
    }
    store_in_refs(state, &format!("__cb_{ref_id}"), BoaValue::from(obj), ctx);
    Ok(ref_id)
}

/// Record the current `on<type>` content attribute as the sync
/// baseline WITHOUT compiling it — the M101 IDL setter calls
/// this before installing its handler, so a later sync sees the
/// attribute as unchanged and the IDL handler (the most recent
/// writer) keeps winning until the attribute CHANGES. No compile
/// happens here: compiling now would record a syntax error for a
/// body that never runs while shadowed.
pub(crate) fn note_inline_attribute(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    event_type: &str,
) {
    if !EVENT_HANDLER_NAMES.contains(&event_type) {
        return;
    }
    // M119: a body's `on<type>` for a window-reflecting name
    // baselines the WINDOW slot, not the node's — the IDL
    // setter on the body element is a window write (same rule
    // as `sync_inline_handler` below).
    if is_window_reflecting_target(node, event_type) {
        note_window_inline_attribute(state, node, event_type);
        return;
    }
    let ptr = Rc::as_ptr(node) as *const () as usize;
    let key = (ptr, event_type.to_string());
    let attr = {
        let borrowed = node.borrow();
        borrowed
            .get_attribute(&format!("on{event_type}"))
            .map(str::to_string)
    };
    let mut borrowed = state.borrow_mut();
    borrowed
        .node_inline_handlers
        .entry(key)
        .or_insert_with(|| InlineHandlerState {
            last_attribute: None,
            ref_id: None,
        })
        .last_attribute = attr;
}

/// Record the body's current `on<type>` content attribute as
/// the WINDOW slot's sync baseline WITHOUT compiling it
/// (M119): the window-side mirror of `note_inline_attribute`.
/// Called by the element IDL setter (body `on<type>`) and by
/// the window IDL setter (`window.on<type>`) — both are writes
/// to the same slot, so both must baseline the attribute, or a
/// later dispatch sync would clobber the IDL handler with the
/// stale attribute (the most-recent-writer rule). `node` is the
/// body / frameset element the attribute was read from.
pub(crate) fn note_window_inline_attribute(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    event_type: &str,
) {
    if !EVENT_HANDLER_NAMES.contains(&event_type) {
        return;
    }
    let attr = {
        let borrowed = node.borrow();
        borrowed
            .get_attribute(&format!("on{event_type}"))
            .map(str::to_string)
    };
    state
        .borrow_mut()
        .window_inline_handlers
        .entry(event_type.to_string())
        .or_insert_with(|| InlineHandlerState {
            last_attribute: None,
            ref_id: None,
        })
        .last_attribute = attr;
}

/// Reconcile the `on<event_type>` content attribute with the live
/// `on*` entry for this node (M106, lazy compile at dispatch).
/// Called at the top of `run_phase` (before the listeners
/// snapshot) and by the M101 node getter (compile-on-read).
///
/// Only the 94 IDL table names have content attributes — any other
/// `on<type>` attribute is just an unknown attribute and is never
/// compiled. The attribute value is compared against the last
/// synced value: equal → nothing (the steady state, and the
/// IDL-cleared case — the slot stays null until the attribute
/// CHANGES); different → the attribute is the most recent writer,
/// so it wins: the live `on*` entry (IDL or inline) is removed
/// and the new value is compiled and pushed as a bubble-phase
/// `ListenerEntry` (or, when the attribute is gone, nothing is
/// pushed). A compile failure pushes NO entry and records the
/// error via the M96 `errors_staging` path ONCE per distinct
/// source — the failed source IS recorded as `last_attribute`,
/// so the next dispatch does not re-error.
pub(crate) fn sync_inline_handler(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    event_type: &str,
) {
    if !EVENT_HANDLER_NAMES.contains(&event_type) {
        return;
    }
    // M201 H2/H3: inline handlers are page script — blocked
    // by sandbox without allow-scripts and by CSP script-src
    // without 'unsafe-inline'.
    {
        let borrowed = state.borrow();
        let shared = borrowed.shared.borrow();
        if shared
            .sandbox
            .is_some_and(|flags| !flags.allow_scripts)
            || !shared.policy.allows_inline_script_attr()
        {
            return;
        }
    }
    // M119: a body's `on<type>` for a window-reflecting name
    // syncs into the WINDOW slot, not the node's — the body
    // element exposes the window's handler (spec §8.1.8.1).
    // A `load` event dispatched AT the body node therefore
    // does NOT run it (it is not a body listener; the M110
    // control — body's `addEventListener("load")` silent on
    // window load — is preserved by construction, since the
    // node walk never reads `window_listeners`).
    if is_window_reflecting_target(node, event_type) {
        sync_window_inline_handler(ctx, state, node, event_type);
        return;
    }
    let ptr = Rc::as_ptr(node) as *const () as usize;
    let key = (ptr, event_type.to_string());
    // Take the values out FIRST (explicit scopes): a `borrow()`
    // temporary in a chained expression outlives its statement,
    // so a later `borrow_mut()` in this function would panic
    // ("RefCell already borrowed") — the same trap the M101
    // setter comment warns about.
    let attr = {
        let borrowed = node.borrow();
        borrowed
            .get_attribute(&format!("on{event_type}"))
            .map(str::to_string)
    };
    let last = {
        let borrowed = state.borrow();
        borrowed
            .node_inline_handlers
            .get(&key)
            .and_then(|s| s.last_attribute.clone())
    };
    if attr == last {
        return;
    }
    // The attribute changed since the last sync: it wins over any
    // live on* entry.
    remove_live_on_handler(state, &key, ctx);
    let mut new_ref = None;
    if let Some(body) = &attr {
        match compile_inline_handler(ctx, state, node, body, false) {
            Ok(ref_id) => {
                state
                    .borrow_mut()
                    .listeners
                    .entry(key.clone())
                    .or_default()
                    .push(ListenerEntry {
                        ref_id,
                        capture: false,
                        once: false,
                        passive: false,
                        abort_signal: None,
                    });
                new_ref = Some(ref_id);
            }
            Err(err) => {
                // M176: an inline-handler compile failure is an
                // uncaught handler exception with no thrown JS
                // value — record + report, `error === undefined`.
                record_and_report_callback_error(ctx, state, err, None);
            }
        }
    }
    state.borrow_mut().node_inline_handlers.insert(
        key,
        InlineHandlerState {
            last_attribute: attr,
            ref_id: new_ref,
        },
    );
}

/// Window-slot mirror of `sync_inline_handler` (M119):
/// reconcile the body's `on<event_type>` content attribute
/// with the live entry in `window_listeners`. Same algorithm,
/// same most-recent-writer rule — only the maps differ, and
/// the compile is window-targeted (no scope layers, spec
/// §8.1.8.1 step 9: scope = the realm global env only).
/// Called only for body / frameset nodes + reflecting names,
/// from `sync_inline_handler`'s redirect.
fn sync_window_inline_handler(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    event_type: &str,
) {
    let attr = {
        let borrowed = node.borrow();
        borrowed
            .get_attribute(&format!("on{event_type}"))
            .map(str::to_string)
    };
    let last = {
        let borrowed = state.borrow();
        borrowed
            .window_inline_handlers
            .get(event_type)
            .and_then(|s| s.last_attribute.clone())
    };
    if attr == last {
        return;
    }
    // The attribute changed since the last sync: it wins over any
    // live on* entry in the window slot.
    remove_live_window_on_handler(state, event_type, ctx);
    let mut new_ref = None;
    if let Some(body) = &attr {
        match compile_inline_handler(ctx, state, node, body, true) {
            Ok(ref_id) => {
                state
                    .borrow_mut()
                    .window_listeners
                    .entry(event_type.to_string())
                    .or_default()
                    .push(ListenerEntry {
                        ref_id,
                        capture: false,
                        once: false,
                        passive: false,
                        abort_signal: None,
                    });
                new_ref = Some(ref_id);
            }
            Err(err) => {
                // M176: an inline-handler compile failure is an
                // uncaught handler exception with no thrown JS
                // value — record + report, `error === undefined`.
                record_and_report_callback_error(ctx, state, err, None);
            }
        }
    }
    state.borrow_mut().window_inline_handlers.insert(
        event_type.to_string(),
        InlineHandlerState {
            last_attribute: attr,
            ref_id: new_ref,
        },
    );
}

/// Sync the body's window-reflecting `on<type>` attribute into
/// the window slot before a window dispatch of that type
/// (M119): the window-side entry point. Document-realm only
/// (via `sync_inline_handler_for_dispatch`) — a sandbox walk
/// never compiles the body's attribute (it belongs to main).
/// Called at the top of `dispatch_event_at_window` (covers
/// `load`, `hashchange`, `popstate`, `message`, and every other
/// window dispatch, including the M113 drain replay) and by the
/// window `on*` getter (compile-on-read parity with the M101
/// node getter). A no-op when the document has no body /
/// frameset, or when the attribute is unchanged since the last
/// sync — so an IDL-set handler (the most recent writer) is
/// never clobbered by a stale attribute.
pub(crate) fn sync_body_window_handler(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_type: &str,
) {
    if !EVENT_HANDLER_NAMES.contains(&event_type) {
        return;
    }
    let Some(body) = body_element(state) else {
        return;
    };
    sync_inline_handler_for_dispatch(ctx, state, &body, event_type);
}

/// Dispatch-path inline-handler sync (M111 §2.9): `run_phase`
/// calls this instead of `sync_inline_handler`. In the document
/// realm it IS `sync_inline_handler` (compile the attribute into
/// the live `on*` entry, same as before). In a sandbox realm it
/// is a no-op — the inline handler belongs to the element's node
/// document, so it must compile and run in the MAIN runtime; the
/// engine drain replays the whole dispatch there (the entry was
/// queued by `dispatch_event_at_node`). Compiling here would bind
/// the handler to the sandbox global (`window.__log` set by
/// `page.evaluate` would read as `undefined` — the M111
/// regression that broke `page.select`'s `onchange`). The
/// compile-on-read getter and the `<body onload>` bridge keep
/// calling `sync_inline_handler` directly: they need a function
/// value in the calling realm, and their entries are excluded
/// from a sandbox walk's snapshot below.
pub(crate) fn sync_inline_handler_for_dispatch(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    event_type: &str,
) {
    if state.borrow().is_document_realm {
        sync_inline_handler(ctx, state, node, event_type);
    }
}

/// Run one node of one phase. `phase` selects the listeners:
/// `Some(true)` capture, `Some(false)` bubble, `None` target (all,
/// registration order). Returns false when propagation was stopped.
///
/// M121: `merged` is the merged-walk peer (`None` for a
/// document-realm walk) — when present, the main realm's JS
/// listeners for this (node, phase) run right after this realm's
/// own (sandbox-first order), before the Rust listeners below.
fn run_phase(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
    phase: Option<bool>,
    merged: &Option<MergedPeer>,
) -> bool {
    let event_type = event_state.borrow().event_type.clone();
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.current_target = Some(node.clone());
        // A node phase clears the window flag set by the window
        // capture phase (M24).
        borrowed.current_target_is_window = false;
        borrowed.event_phase = phase_value(phase);
    }

    // M106: lazy-compile the `on<type>` content attribute (if
    // any) into the live `on*` entry before snapshotting — one
    // call per node per phase covers the target AND every
    // ancestor (capture + bubble).
    sync_inline_handler_for_dispatch(ctx, state, node, &event_type);

    // --- JS listeners (snapshot; later additions don't run now) ---
    let ptr = Rc::as_ptr(node) as *const () as usize;
    let entries: Vec<ListenerEntry> = {
        let borrowed = state.borrow();
        // M111 §2.9 (kept by M121): in a sandbox walk, an inline
        // entry compiled by the compile-on-read getter lives in
        // THIS realm's listeners — invoking it here would run the
        // handler against the sandbox global AND the merged main
        // phase would run it again in main. Skip it: the merged
        // main phase owns inline handlers (it compiles the
        // attribute in main and runs it there, synchronously).
        // (IDL-set entries — `node_on_handlers` — are NOT
        // skipped: a handler set from this realm runs here.)
        let inline_ref = if borrowed.is_document_realm {
            None
        } else {
            borrowed
                .node_inline_handlers
                .get(&(ptr, event_type.clone()))
                .and_then(|s| s.ref_id)
        };
        match borrowed.listeners.get(&(ptr, event_type.clone())) {
            Some(list) => list
                .iter()
                .filter(|e| {
                    if Some(e.ref_id) == inline_ref {
                        return false;
                    }
                    match phase {
                        Some(capture) => e.capture == capture,
                        None => true,
                    }
                })
                .cloned()
                .collect(),
            None => Vec::new(),
        }
    };
    let mut once_fired: Vec<u64> = Vec::new();
    for entry in &entries {
        if event_state.borrow().immediate_propagation_stopped {
            break;
        }
        let this = BoaValue::from(wrap_node(node, ctx, state));
        match call_listener_callback(
            ctx,
            state,
            entry,
            event_state,
            &this,
            &[BoaValue::from(event_obj.clone())],
        ) {
            Ok(_) => {}
            Err((err, thrown)) => {
                record_and_report_callback_error(ctx, state, err, thrown)
            }
        }
        if entry.once {
            once_fired.push(entry.ref_id);
        }
    }
    if !once_fired.is_empty() {
        if let Some(list) = state
            .borrow_mut()
            .listeners
            .get_mut(&(ptr, event_type.clone()))
        {
            list.retain(|e| !once_fired.contains(&e.ref_id));
        }
        for id in &once_fired {
            delete_from_refs(state, &format!("__cb_{id}"), ctx);
        }
    }

    // M121: merged walk — the main realm's JS listeners for this
    // (node, phase) run in the same walk, right after this realm's
    // own. Skipped when propagation already stopped: the walk is
    // over. When the main phase reports stopped, the walk ends
    // here — the Rust listeners below must not run then either.
    if let Some(merged) = merged {
        if !event_state.borrow().immediate_propagation_stopped {
            if !run_phase_merged_main(merged, node, event_state, phase) {
                return false;
            }
        }
    }

    // M187: Rust listeners are on the SAME object — they run
    // after stopPropagation, skipped only by
    // stopImmediatePropagation.
    if event_state.borrow().immediate_propagation_stopped {
        return false;
    }

    // --- Rust listeners (same node, same phase) ---
    let mut rust_event = Event {
        event_type: event_type.clone(),
        bubbles: event_state.borrow().bubbles,
        cancelable: event_state.borrow().cancelable,
        composed: event_state.borrow().composed,
        default_prevented: event_state.borrow().default_prevented,
        propagation_stopped: event_state.borrow().propagation_stopped,
        immediate_propagation_stopped: event_state
            .borrow()
            .immediate_propagation_stopped,
        target: event_state.borrow().target.clone(),
        current_target: Some(node.clone()),
    };
    let continues = invoke_listeners(node, &mut rust_event, phase);
    // Mirror the Rust side back into the shared state.
    let mut borrowed = event_state.borrow_mut();
    borrowed.propagation_stopped |= rust_event.propagation_stopped;
    borrowed.immediate_propagation_stopped |= rust_event.immediate_propagation_stopped;
    borrowed.default_prevented |= rust_event.default_prevented;
    drop(borrowed);

    continues && !event_state.borrow().propagation_stopped
}
