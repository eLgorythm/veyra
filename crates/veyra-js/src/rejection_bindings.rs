//! `unhandledrejection` / `rejectionhandled` +
//! `PromiseRejectionEvent` (M194, HTML §8.1.4.7).
//!
//! Boa 0.22 exposes `HostHooks::promise_rejection_tracker`
//! (Reject when a promise rejects unhandled, Handle when the
//! first handler attaches to an already-rejected promise).
//! `VeyraHostHooks` forwards both into the per-realm
//! [`RejectionTracker`] shared with `HostState`. The tracker
//! NEVER fires synchronously: entries queue here and
//! `dispatch_rejection_events` runs at the tick task pump
//! (after microtasks, like `postMessage` delivery), so a
//! handler attached before the pump cancels the event — the
//! HTML "notify about rejected promises" task shape.
//!
//! The reason is read at notify time through the public
//! `JsPromise::state()` (the research note's internal-catch
//! workaround is unnecessary — and would have poisoned the
//! Handle signal by marking the promise handled). After the
//! event fires the entry stays
//! outstanding; a later user handler marks it handled-late
//! and the next pump fires `rejectionhandled`.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::builtins::promise::OperationType;
use boa_engine::object::FunctionObjectBuilder;
use boa_engine::{js_string, Context, JsObject, JsString, JsValue as BoaValue};

use crate::bindings::{
    arg_string, define_accessor, define_data, get_from_refs, make_native, native_fn,
    parse_event_init, store_in_refs, this_event_state, this_is_constructed, type_error,
    wrap_event_with_proto, EventState,
};
use crate::runtime::{boa_error_to_js, HostState, JsError};

/// One tracked rejection.
struct RejectionEntry {
    promise: JsObject,
    /// The `unhandledrejection` event has fired; the entry is
    /// outstanding until a handler attaches.
    notified: bool,
    /// A user handler attached after notification —
    /// `rejectionhandled` is owed at the next pump.
    handled_late: bool,
}

/// Per-realm rejection queue, shared between the Boa
/// `HostHooks` (writer) and `HostState` (drain owner).
#[derive(Default)]
pub(crate) struct RejectionTracker {
    entries: Vec<RejectionEntry>,
}

pub(crate) type SharedRejectionTracker = Rc<RefCell<RejectionTracker>>;

impl RejectionTracker {
    /// `HostPromiseRejectionTracker` sink (called from
    /// `VeyraHostHooks` inside Boa promise machinery — must
    /// not run JS or borrow `HostState`).
    pub(crate) fn track(&mut self, promise: &JsObject, operation: OperationType) {
        match operation {
            OperationType::Reject => {
                if !self
                    .entries
                    .iter()
                    .any(|e| JsObject::equals(&e.promise, promise))
                {
                    self.entries.push(RejectionEntry {
                        promise: promise.clone(),
                        notified: false,
                        handled_late: false,
                    });
                }
            }
            OperationType::Handle => {
                if let Some(pos) = self
                    .entries
                    .iter()
                    .position(|e| JsObject::equals(&e.promise, promise))
                {
                    if self.entries[pos].notified {
                        self.entries[pos].handled_late = true;
                    } else {
                        // Handled before the notify task ran:
                        // no event, ever (HTML).
                        self.entries.remove(pos);
                    }
                }
            }
        }
    }
}

/// `PromiseRejectionEvent.prototype`: chains to
/// `Event.prototype`; `promise` / `reason` read the own
/// `__promise` / `__reason` slots (the `ErrorEvent` pattern).
fn build_promise_rejection_event_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_proto: &JsObject,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(Some(event_proto.clone()), ());
    for (name, key) in [("promise", "__promise"), ("reason", "__reason")] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, _state, ctx| {
            let _ = this_event_state(this)?;
            let Some(obj) = this.as_object() else {
                return Err(type_error("getter called on a non-object"));
            };
            Ok(obj
                .get(JsString::from(key), ctx)
                .unwrap_or(BoaValue::undefined()))
        });
        define_accessor(&proto, name, Some(get), None, ctx)?;
    }
    Ok(proto)
}

fn wrap_promise_rejection_event(
    event_state: Rc<RefCell<EventState>>,
    promise: BoaValue,
    reason: BoaValue,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> JsObject {
    let proto = get_from_refs(state, "__promise_rejection_event_proto", ctx)
        .expect("promise rejection event proto not installed")
        .as_object()
        .expect("promise rejection event proto not an object");
    let obj = wrap_event_with_proto(event_state, &proto, ctx);
    let _ = define_data(&obj, "__promise", promise, true, false, true, ctx);
    let _ = define_data(&obj, "__reason", reason, true, false, true, ctx);
    obj
}

/// Install `PromiseRejectionEvent` (window + worker). The
/// `onunhandledrejection` / `onrejectionhandled` handler
/// properties already exist (window handler table; worker
/// on-handler pair added in `install_worker_globals`).
pub(crate) fn install_promise_rejection_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let event_proto = get_from_refs(state, "__event_proto", ctx)
        .and_then(|v| v.as_object())
        .expect("event proto installed before rejection event");
    let proto = build_promise_rejection_event_proto(ctx, state, &event_proto)?;
    store_in_refs(
        state,
        "__promise_rejection_event_proto",
        BoaValue::from(proto.clone()),
        ctx,
    );
    let native = make_native(state, move |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "PromiseRejectionEvent constructor must be called with 'new'",
            ));
        }
        let event_type = arg_string(args, 0, ctx)?;
        if event_type.is_empty() {
            return Err(type_error(
                "PromiseRejectionEvent constructor: type is required",
            ));
        }
        // PromiseRejectionEventInit: promise is REQUIRED
        // (WebIDL) — a missing init or missing member throws.
        let init = args.get(1).and_then(|v| v.as_object());
        let promise = match init
            .as_ref()
            .and_then(|o| o.get(js_string!("promise"), ctx).ok())
        {
            Some(v) if !v.is_undefined() => v,
            _ => {
                return Err(type_error(
                    "PromiseRejectionEvent constructor: init.promise is required",
                ))
            }
        };
        let reason = init
            .as_ref()
            .and_then(|o| o.get(js_string!("reason"), ctx).ok())
            .unwrap_or(BoaValue::undefined());
        let (bubbles, cancelable, composed) = parse_event_init(args.get(1), ctx);
        let event_state = Rc::new(RefCell::new(EventState::new(
            event_type, bubbles, cancelable, composed,
        )));
        Ok(BoaValue::from(wrap_promise_rejection_event(
            event_state,
            promise,
            reason,
            ctx,
            state,
        )))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("PromiseRejectionEvent")
        .length(2)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    ctx.global_object()
        .set(js_string!("PromiseRejectionEvent"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

/// Tick task pump: fire owed `unhandledrejection` (cancelable,
/// per HTML) and `rejectionhandled` events at the global.
/// Returns true when anything fired (caller re-drains jobs).
pub(crate) fn dispatch_rejection_events(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> bool {
    let tracker = state.borrow().rejection_tracker.clone();
    // Snapshot owed events first; handlers may attach
    // handlers (mutating the tracker) mid-dispatch. The
    // reason comes from `JsPromise::state()` — no handler is
    // attached, so a later user handler still produces the
    // Handle signal that owes `rejectionhandled`.
    enum Owed {
        Unhandled(JsObject, BoaValue),
        Handled(JsObject, BoaValue),
    }
    fn reason_of(promise: &JsObject) -> BoaValue {
        match boa_engine::object::builtins::JsPromise::from_object(promise.clone()) {
            Ok(p) => match p.state() {
                boa_engine::builtins::promise::PromiseState::Rejected(reason) => reason,
                _ => BoaValue::undefined(),
            },
            Err(_) => BoaValue::undefined(),
        }
    }
    let owed: Vec<Owed> = {
        let mut t = tracker.borrow_mut();
        let mut owed = Vec::new();
        for entry in t.entries.iter_mut() {
            if !entry.notified {
                entry.notified = true;
                owed.push(Owed::Unhandled(
                    entry.promise.clone(),
                    reason_of(&entry.promise),
                ));
            } else if entry.handled_late {
                owed.push(Owed::Handled(
                    entry.promise.clone(),
                    reason_of(&entry.promise),
                ));
            }
        }
        t.entries.retain(|e| !(e.notified && e.handled_late));
        owed
    };
    if owed.is_empty() {
        return false;
    }
    for item in owed {
        let (event_type, promise, reason, cancelable) = match item {
            Owed::Unhandled(p, r) => ("unhandledrejection", p, r, true),
            Owed::Handled(p, r) => ("rejectionhandled", p, r, false),
        };
        let event_state = Rc::new(RefCell::new(EventState::new(
            event_type.to_string(),
            false,
            cancelable,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let event_obj = wrap_promise_rejection_event(
            event_state.clone(),
            BoaValue::from(promise),
            reason,
            ctx,
            state,
        );
        crate::events::sync_body_window_handler(ctx, state, event_type);
        let _ = crate::events::dispatch_event_at_window_local(ctx, state, &event_state, &event_obj);
    }
    true
}
