use super::*;

#[cfg(feature = "js")]
impl BoaRuntime {

    /// Run all queued microtask jobs (promises, `queueMicrotask`).
    /// Returns the number of HOST jobs run (microtasks queued by
    /// Veyra natives); promise continuations are not counted. A job
    /// that throws is recorded as a script error; `run_jobs` bails
    /// on the first error, so draining stops there — honestly, not
    /// silently.
    pub fn drain_jobs(&mut self) -> usize {
        let before = self.state.borrow().host_jobs_run;
        if let Err(err) = self.context.run_jobs() {
            self.state
                .borrow_mut()
                .errors_staging
                .push(boa_error_to_js(&err, None));
        }
        let drained = self.state.borrow().host_jobs_run - before;
        self.drain_staging();
        drained
    }

    /// M114: set this runtime's timer clock (`HostState.now`) to
    /// wall-clock time WITHOUT firing timers or draining jobs.
    /// A clock set, not a tick: a timer created after the
    /// refresh gets `due = fresh_now + delay`, so a `setTimeout`
    /// created after a blocking command resolves in ~its delay
    /// instead of at the next tick. A timer created BEFORE the
    /// refresh keeps its old `due` — after a refresh it may
    /// already be overdue in wall time, and a later tick fires
    /// it (correct: it IS overdue). Called ONLY from the engine
    /// layer at command start (`Engine::refresh_js_clocks`) —
    /// never from `eval` or any other runtime JS entry point:
    /// the driven-clock contract pinned by the timer unit tests
    /// assumes `now` moves only via `tick()` with an explicit
    /// `Instant`.
    pub fn refresh_now(&mut self) {
        self.state.borrow_mut().now = Instant::now();
    }

    /// Fire due timers (in due order), then drain microtask jobs.
    /// Returns the number of timer callbacks fired. A timer callback
    /// that throws records a script error and never crashes the
    /// engine; one-shot timers are removed before their callback
    /// runs, so a callback that clears itself is a no-op. Timers
    /// created during this tick fire on a later tick.
    pub fn tick(&mut self, now: Instant) -> usize {
        self.state.borrow_mut().now = now;
        // M265: CSS animations/transitions sync at the tick
        // point (creates load-time animations, diffs style
        // changes made since the last tick). No-op when the
        // DOM-change generation has not moved.
        crate::waapi_bindings::sync_css_animations(&mut self.context, &self.state);
        // M111 §2.9: cross-realm `MutationObserver` delivery —
        // drain the shared mutation log into this runtime's
        // observers first, so the delivery jobs scheduled here run
        // at the `drain_jobs()` at the end of this same tick.
        crate::bindings::drain_shared_mutations(&mut self.context, &self.state);
        // M227: dialog close events are queued tasks.
        let pending_close: Vec<_> = std::mem::take(&mut self.state.borrow_mut().pending_dialog_close);
        for node in pending_close {
            crate::events::dispatch_js_event(&mut self.context, &self.state, &node, "close", false, false);
        }
        // M262: popover toggle events are queued tasks.
        let pending_toggle: Vec<_> =
            std::mem::take(&mut self.state.borrow_mut().pending_popover_toggle);
        for (node, old, new) in pending_toggle {
            crate::document_batch::dispatch_toggle_event(
                &node, "toggle", old, new, &self.state, &mut self.context,
            );
        }
        // M263: fullscreenchange/error are queued tasks,
        // bubbling from the element.
        let pending_fs: Vec<_> =
            std::mem::take(&mut self.state.borrow_mut().pending_fullscreen_events);
        for (node, name) in pending_fs {
            crate::events::dispatch_js_event(
                &mut self.context, &self.state, &node, name, true, false,
            );
        }
        // M236: coalesced selectionchange task. A hook moving
        // the selection range (mutation) also queues it via
        // the range's `changed` flag.
        if self.state.borrow().is_document_realm {
            let (pending, root) = {
                let state = self.state.borrow();
                let mut pending = state.selectionchange_pending.replace(false);
                if let Some(range) = state.selection.borrow().as_ref() {
                    if range.borrow().changed {
                        range.borrow_mut().changed = false;
                        pending = true;
                    }
                }
                let root = state.shared.borrow().document_root.clone();
                (pending, root)
            };
            if pending {
                crate::events::dispatch_js_event(
                    &mut self.context, &self.state, &root, "selectionchange", true, false,
                );
            }
        }
        // Snapshot the due timers first: callbacks may add, clear
        // or reschedule timers.
        let mut due: Vec<(u64, Timer)> = self
            .state
            .borrow()
            .timers
            .iter()
            .filter(|(_, t)| t.due <= now)
            .map(|(id, t)| (*id, t.clone()))
            .collect();
        due.sort_by_key(|(_, t)| t.due);
        let mut fired = 0;
        for (id, timer) in due {
            // The timer may have been cleared by an earlier callback.
            let Some(current) = self.state.borrow().timers.get(&id).cloned() else {
                continue;
            };
            // Remove / reschedule BEFORE invoking: the callback may
            // clear or re-set the same timer.
            match current.kind {
                TimerKind::Timeout => {
                    self.state.borrow_mut().timers.remove(&id);
                }
                TimerKind::Interval => {
                    // Clamp a 0 ms interval to 1 ms: a 0 ms interval
                    // rescheduled to `now` would fire again in the
                    // same tick forever.
                    let step = current.interval.max(Duration::from_millis(1));
                    if let Some(t) = self.state.borrow_mut().timers.get_mut(&id) {
                        t.due = now + step;
                    }
                }
            }
            let this = BoaValue::from(self.context.global_object());
            match crate::bindings::call_stored_callback_thrown(
                &mut self.context,
                &self.state,
                timer.ref_id,
                &this,
                &[],
            ) {
                Ok(_) => {}
                Err((err, thrown)) => crate::events::record_and_report_callback_error(
                    &mut self.context,
                    &self.state,
                    err,
                    thrown,
                ),
            }
            fired += 1;
            if current.kind == TimerKind::Timeout {
                crate::bindings::delete_from_refs(
                    &self.state,
                    &format!("__cb_{}", timer.ref_id),
                    &mut self.context,
                );
            }
        }
        // `requestAnimationFrame` callbacks (M35): snapshot the
        // pending map first — a callback that registers a new rAF
        // during this drain fires on the NEXT tick, not this one
        // (spec). Each callback runs with `this` = the global
        // object and one argument, the `performance.now()`
        // timestamp at call time. A throwing callback records a
        // script error and never stops the others. The return
        // value still counts TIMER callbacks only (see the doc
        // comment above); rAF firings are not added to it.
        let mut pending: Vec<(u64, u64)> = {
            let mut state = self.state.borrow_mut();
            let pending: Vec<(u64, u64)> = state
                .raf_callbacks
                .iter()
                .map(|(id, ref_id)| (*id, *ref_id))
                .collect();
            state.raf_callbacks.clear();
            pending
        };
        // Registration order = ascending rAF id (spec).
        pending.sort_by_key(|(id, _)| *id);
        let timestamp = (now - self.state.borrow().shared.borrow().time_origin).as_secs_f64() * 1000.0;
        for (_id, ref_id) in pending {
            let this = BoaValue::from(self.context.global_object());
            match crate::bindings::call_stored_callback_thrown(
                &mut self.context,
                &self.state,
                ref_id,
                &this,
                &[BoaValue::from(timestamp)],
            ) {
                Ok(_) => {}
                Err((err, thrown)) => crate::events::record_and_report_callback_error(
                    &mut self.context,
                    &self.state,
                    err,
                    thrown,
                ),
            }
            crate::bindings::delete_from_refs(
                &self.state,
                &format!("__cb_{ref_id}"),
                &mut self.context,
            );
        }
        // M234: `requestIdleCallback` — the tick is the idle
        // point; callbacks registered before this tick run
        // now (a callback registering another waits a tick).
        crate::navigator_window_bindings::fire_idle_callbacks(
            &mut self.context,
            &self.state,
            now,
        );
        // `ResizeObserver` delivery (M198): after rAF (the
        // update-rendering order), before the task polls. The
        // engine lays out before `tick_js`, so sizes read here
        // are post-mutation. Worker realms have no observers
        // (the global is Window-only), so this is a no-op there.
        crate::resize::deliver_resize_entries(&mut self.context, &self.state);
        // `scroll` events (M210): after rAF/RO, before IO
        // delivery (a scroll handler's mutations defer IO to
        // the next tick via the mutated flag, geometry is
        // stale until the engine relayouts).
        crate::scroll_bindings::dispatch_scroll_events(&mut self.context, &self.state);
        // `IntersectionObserver` delivery (M210): initial
        // entries + threshold/isIntersecting changes.
        crate::intersection::deliver_intersection_entries(&mut self.context, &self.state);
        // `WebSocket` inbound poll (M82): drain each live
        // socket's channel and enqueue delivery jobs; the jobs
        // run on the `drain_jobs()` below, in the same tick —
        // this is the pump point that delivers messages to an
        // idle page (Risk #1, resolved — see `ws_bindings.rs`).
        crate::ws_bindings::poll_ws_inbound(&mut self.context, &self.state);
        // `EventSource` inbound poll (M254): same pump point.
        crate::eventsource_bindings::poll_sse_inbound(&mut self.context, &self.state);
        // M208 (A200-H11): async fetch/XHR completion poll —
        // same pump point as the WS poll; settlements enqueue
        // as jobs / resolve deferreds and run on the
        // `drain_jobs()` below, in this same tick.
        crate::bindings::poll_async_fetch(&mut self.context, &self.state);
        // `Worker` inbound poll (M120): a worker runtime drains
        // its own `worker_inbound` queue and dispatches one
        // `message` event per payload, synchronously in this
        // tick — the same pump point as the WS poll above, so a
        // page sitting idle after `postMessage` delivers to the
        // worker with no new command. Non-worker runtimes have
        // no worker id and skip this entirely.
        // M185: bind first — a `borrow()` temporary in an
        // if-let scrutinee lives for the whole block, and the
        // inbound dispatch below runs JS callbacks whose throw
        // recording needs `borrow_mut` (panic = engine death).
        let worker_id = self.state.borrow().worker_id.get();
        if let Some(worker_id) = worker_id {
            let payloads: Vec<crate::indexed_db::IdbValue> = {
                let shared_rc = self.state.borrow().shared.clone();
                let guard = shared_rc.borrow_mut();
                let mut inbound = guard.worker_inbound.borrow_mut();
                match inbound.get_mut(&worker_id) {
                    Some(queue) => {
                        let drained: Vec<crate::indexed_db::IdbValue> = queue.drain(..).collect();
                        drained
                    }
                    None => Vec::new(),
                }
            };
            for payload in &payloads {
                crate::worker_bindings::dispatch_worker_inbound(
                    &mut self.context,
                    &self.state,
                    payload,
                );
            }
        }
        let _ = self.drain_jobs();
        // M191: `window.postMessage` delivery — after this
        // realm's microtasks (a message is a task, never a
        // microtask), only in the document realm (sandbox
        // realms share the tab's registry and must not steal
        // the delivery). Messages queued by handlers during
        // this drain wait for the target's next tick.
        if self.state.borrow().is_document_realm {
            let own_frame = self
                .state
                .borrow()
                .shared
                .borrow()
                .frame_id
                .unwrap_or(0);
            let messages: Vec<WindowMessage> = {
                let registry = self.state.borrow().shared.borrow().frames.clone();
                match registry {
                    Some(registry) => {
                        let mut registry = registry.borrow_mut();
                        let mut mine = Vec::new();
                        let mut rest = VecDeque::new();
                        while let Some(message) = registry.pending_messages.pop_front() {
                            if message.target_frame == own_frame {
                                mine.push(message);
                            } else {
                                rest.push_back(message);
                            }
                        }
                        registry.pending_messages = rest;
                        mine
                    }
                    None => Vec::new(),
                }
            };
            let had_messages = !messages.is_empty();
            for message in messages {
                crate::frame_bindings::dispatch_window_message(
                    &mut self.context,
                    &self.state,
                    &message,
                );
            }
            if had_messages {
                let _ = self.drain_jobs();
            }
        }
        // M217: cross-tab `postMessage` delivery — same task
        // pump point, only the tab's top document realm (frame
        // realms receive frame messages above; a popup's
        // opener messages address the top window).
        if self.state.borrow().is_document_realm
            && self.state.borrow().shared.borrow().frame_id.is_none()
        {
            let (registry, own_window) = {
                let shared = self.state.borrow().shared.clone();
                let shared = shared.borrow();
                (shared.windows.clone(), shared.window_id)
            };
            if let (Some(registry), Some(own_window)) = (registry, own_window) {
                let messages = registry.borrow_mut().take_messages_for(own_window);
                let had = !messages.is_empty();
                for message in messages {
                    crate::frame_bindings::dispatch_tab_window_message(
                        &mut self.context,
                        &self.state,
                        &message,
                    );
                }
                if had {
                    let _ = self.drain_jobs();
                }
            }
        }
        // M193: `MessagePort` delivery — same task pump
        // point, every realm (document / sandbox / worker)
        // drains only ports it owns (`host_id` match inside).
        // M221: `BroadcastChannel` delivery — same pump point.
        if crate::broadcast_bindings::dispatch_broadcast_messages(
            &mut self.context,
            &self.state,
        ) {
            let _ = self.drain_jobs();
        }
        if crate::message_channel_bindings::dispatch_port_messages(
            &mut self.context,
            &self.state,
        ) {
            let _ = self.drain_jobs();
        }
        // M231: IndexedDB abnormal-close detection — a
        // connection whose database was deleted from another
        // realm/tab fires its `close` event here.
        if crate::indexed_db_bindings::check_idb_forced_close(
            &mut self.context,
            &self.state,
        ) {
            let _ = self.drain_jobs();
        }
        // M194: rejection notify task — after microtasks, so
        // a handler attached before this pump cancels the
        // event (HTML notify-about-rejected-promises).
        if crate::rejection_bindings::dispatch_rejection_events(
            &mut self.context,
            &self.state,
        ) {
            let _ = self.drain_jobs();
        }
        self.drain_staging();
        fired
    }

    /// Point this sandbox realm at its document (main) runtime
    /// (M121): the merged walk runs the main realm's listeners
    /// for the same (node, type, phase) inside the sandbox walk.
    /// Called by the engine right after `new_sandbox`. Calling
    /// it on a document/worker runtime is a caller bug (their
    /// peer stays `None` — a main walk never merges); the engine
    /// only ever calls it on a fresh sandbox runtime.
    pub fn set_merged_peer(&mut self, peer: Rc<RefCell<BoaRuntime>>) {
        self.state.borrow_mut().merged_peer = Some(peer);
    }

    /// M229: dispatch into THIS realm only (no merged main
    /// listeners), and only when `target` lives in this
    /// realm's document. The engine replays file-input
    /// `input`/`change`/`cancel` into sandbox (utility)
    /// realms after the document-realm dispatch, because
    /// automation registers its wait listener there
    /// (Playwright directory upload) while the selection is
    /// set from the document realm.
    pub fn dispatch_event_isolated(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        bubbles: bool,
        cancelable: bool,
    ) -> bool {
        let root = self.state.borrow().shared.borrow().document_root.clone();
        let mut cur = Some(target.clone());
        let mut in_doc = false;
        while let Some(node) = cur {
            if Rc::ptr_eq(&node, &root) {
                in_doc = true;
                break;
            }
            cur = veyra_dom::parent_node(&node);
        }
        // A detached picker input is not in the document,
        // but automation's wait listener may still be
        // registered on it in this realm — that registration
        // is exactly the signal to dispatch here.
        let ptr = Rc::as_ptr(target) as *const () as usize;
        let has_listener = self
            .state
            .borrow()
            .listeners
            .get(&(ptr, event_type.to_string()))
            .map(|list| !list.is_empty())
            .unwrap_or(false);
        if !in_doc && !has_listener {
            return true;
        }
        self.state.borrow_mut().suppress_merged_peer = true;
        let result = self.dispatch_event(target, event_type, bubbles, cancelable);
        self.state.borrow_mut().suppress_merged_peer = false;
        result
    }

    /// Run `f` with this runtime's live context + host state
    /// (M121): the merged walk borrows the MAIN runtime per
    /// phase through this — the borrow never spans a whole
    /// walk, so a nested dispatch from a listener can borrow
    /// the peer again instead of hitting an already-borrowed
    /// `RefCell` (a main listener's nested dispatch runs in
    /// the main realm, which has no peer; a sandbox listener's
    /// nested dispatch runs while the peer is unborrowed,
    /// between phases — see `events::run_phase_merged_main`).
    pub(crate) fn with_live<R>(
        &mut self,
        f: impl FnOnce(&mut Context, &Rc<RefCell<HostState>>) -> R,
    ) -> R {
        f(&mut self.context, &self.state)
    }

    /// Dispatch `event_type` at `target` through the unified walk:
    /// JS listeners (from `HostState`) and Rust listeners (from
    /// `veyra-dom`), capture → target → bubble. Returns `false`
    /// when the event was cancelable and its default was prevented.
    pub fn dispatch_event(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        bubbles: bool,
        cancelable: bool,
    ) -> bool {
        let pre = if event_type == "click" {
            crate::form::begin_click_activation(&self.state, target)
        } else {
            None
        };
        let result = crate::events::dispatch_js_event(
            &mut self.context,
            &self.state,
            target,
            event_type,
            bubbles,
            cancelable,
        );
        self.drain_staging();
        // M66: a `click` whose default was NOT prevented runs
        // the click default action (toggle / submit / reset).
        // This is the choke point for `dispatch_click` and the
        // engine's generic `dispatch_event(node, "click")` —
        // the mouse path has its own hook in
        // `dispatch_mouse_event`, and JS `click()` /
        // `dispatchEvent` hook theirs in `bindings.rs`.
        if event_type == "click" {
            crate::form::finish_click_activation(
                &mut self.context, &self.state, target, result, pre, true,
            );
        }
        // M268: implicit pointer-capture release after
        // pointerup / pointercancel.
        if matches!(event_type, "pointerup" | "pointercancel") {
            let released = self.state.borrow().shared.borrow_mut()
                .pointer_captures.remove(&1);
            if let Some(node) = released {
                crate::events::dispatch_js_event(
                    &mut self.context, &self.state, &node,
                    "lostpointercapture", true, false,
                );
            }
        }
        result
    }

    /// Dispatch a `click` event (bubbles, cancelable) at `target`.
    pub fn dispatch_click(&mut self, target: &NodeRef) -> bool {
        self.dispatch_event(target, "click", true, true)
    }

    /// Set the selected files of an `<input type=file>` (M195
    /// — the automation seam behind CDP
    /// `DOM.setFileInputFiles` and BiDi `input.setFiles`):
    /// replaces the selection, then fires `input` (bubbles)
    /// and `change` (bubbles) in the file-picker order.
    /// Errors honestly when the node is not a file input.
    /// Runs in THIS runtime — the engine resolves the node's
    /// owner realm first (M190 discipline).
    pub fn set_input_files(
        &mut self,
        target: &NodeRef,
        files: Vec<SelectedFile>,
    ) -> Result<(), String> {
        if target.borrow().tag_name_lower().as_deref() != Some("input")
            || crate::bindings::input_type_of(target) != "file"
        {
            return Err("node is not a file input element".to_string());
        }
        let empty = files.is_empty();
        let mut s = crate::bindings::ensure_input_state(target, &self.state);
        s.files = files;
        crate::bindings::set_input_state(target, &self.state, s);
        if empty {
            // M226: chooser dismissed — `cancel` fires at the
            // input (bubbles), no input/change.
            self.dispatch_event(target, "cancel", true, false);
        } else {
            self.dispatch_event(target, "input", true, false);
            self.dispatch_event(target, "change", true, false);
        }
        Ok(())
    }

    /// Focus `target` through the shared `focus_element`
    /// (`bindings.rs` — the `element.focus()` path, M66
    /// selection preservation included). M126: the seam the
    /// engine's mouse-press path uses to focus the hit target
    /// after an unprevented `mousedown`. `pub` (not
    /// `pub(crate)`): the engine crate calls it, and
    /// `pub(crate)` does not cross crates. No-op for a
    /// non-focusable / disconnected node (checked inside
    /// `focus_element`); no-op when already focused.
    pub fn focus_node(&mut self, target: &NodeRef) {
        crate::bindings::focus_element(&self.state, target, &mut self.context);
    }

    /// The currently focused element, if any (M153: the
    /// accessibility tree's `focused` property reads the same
    /// `active_element` `document.activeElement` reads — one
    /// clone, no new state; `None` when nothing is focused).
    /// `pub` (not `pub(crate)`): the engine crate calls it,
    /// same reason as `focus_node` above.
    pub fn active_element_node(&self) -> Option<NodeRef> {
        self.state.borrow().shared.borrow().active_element.clone()
    }

    /// Dispatch a `MouseEvent` at `target` through the unified
    /// walk (M37): the event object is built directly from
    /// `MouseEventInit` — same shape `new MouseEvent(...)`
    /// produces, same `MouseEvent.prototype` — so JS listeners
    /// see `clientX` / `button` / `detail` / `relatedTarget`
    /// exactly as a page-constructed event. Returns `false`
    /// when the event was cancelable and its default was
    /// prevented, or when the runtime has no `MouseEvent`
    /// prototype installed (never in practice: `install_globals`
    /// always installs it).
    pub fn dispatch_mouse_event(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        init: MouseEventInit,
    ) -> bool {
        // M234: trusted activation-triggering input.
        if matches!(event_type, "mousedown" | "click" | "pointerdown") {
            mark_user_activation(&self.state);
        }
        // M262: light-dismiss on trusted press (spec
        // pointerdown; the engine press event is mousedown).
        if event_type == "mousedown" {
            crate::document_batch::popover_light_dismiss(
                &self.state, &mut self.context, target,
            );
        }
        // M268: pointer capture retargeting — while a capture
        // is held (mouse pointerId 1), pointer + compat mouse
        // events target the capture node, not the hit node.
        let capture_target = if event_type.starts_with("pointer")
            || event_type.starts_with("mouse")
            || matches!(event_type, "click" | "dblclick" | "contextmenu" | "auxclick")
        {
            self.state.borrow().shared.borrow()
                .pointer_captures.get(&1).cloned()
        } else {
            None
        };
        let target_owned;
        let target = match &capture_target {
            Some(node) => { target_owned = node.clone(); &target_owned }
            None => target,
        };
        use crate::bindings::{get_from_refs, wrap_event_with_proto, EventState};
        let Some(proto) = get_from_refs(&self.state, "__mouse_event_proto", &mut self.context)
            .and_then(|v| v.as_object())
        else {
            return false;
        };
        let mut state = EventState::new(
            event_type.to_string(),
            init.bubbles,
            init.cancelable,
            init.composed,
        );
        state.is_trusted = true;
        state.mouse_client_x = init.client_x;
        state.mouse_client_y = init.client_y;
        state.mouse_screen_x = init.screen_x;
        state.mouse_screen_y = init.screen_y;
        state.mouse_button = init.button;
        state.mouse_buttons = init.buttons;
        state.mouse_detail = init.detail as f64;
        state.mouse_alt = init.modifiers & 1 != 0;
        state.mouse_ctrl = init.modifiers & 2 != 0;
        state.mouse_meta = init.modifiers & 4 != 0;
        state.mouse_shift = init.modifiers & 8 != 0;
        state.mouse_movement_x = init.movement_x;
        state.mouse_movement_y = init.movement_y;
        let event_state = Rc::new(RefCell::new(state));
        let event_obj = wrap_event_with_proto(
            event_state.clone(),
            &proto,
            &mut self.context,
        );
        let pre = if event_type == "click" {
            crate::form::begin_click_activation(&self.state, target)
        } else {
            None
        };
        let result = crate::events::dispatch_event_at_node(
            &mut self.context,
            &self.state,
            target,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        // M66: the click default action (toggle / submit / reset)
        // runs only for a `click` whose default was NOT
        // prevented — the CDP mouse path's choke point (the
        // engine calls this for every mouse event kind).
        if event_type == "click" {
            crate::form::finish_click_activation(
                &mut self.context, &self.state, target, result, pre, true,
            );
        }
        result
    }

    /// Dispatch a `popstate` event at the window (M57) with
    /// `event.state` = the target entry's history state (`None` =
    /// no state → `null`). `popstate` never bubbles and is not
    /// cancelable; the `state` own-property follows the M24
    /// `CustomEvent` `detail` pattern. Returns `false` when the
    /// event prototype is missing (never in practice:
    /// `install_globals` always installs it) or the state cannot
    /// be converted back (never in practice: it was cloned from
    /// JS in the first place).
    pub fn dispatch_popstate(&mut self, state_value: Option<&IdbValue>) -> bool {
        use crate::bindings::{wrap_event, EventState};
        let event_state = Rc::new(RefCell::new(EventState::new(
            "popstate".to_string(),
            false,
            false,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let event_obj = wrap_event(event_state.clone(), &mut self.context, &self.state);
        let boa_state = match state_value {
            Some(value) => {
                match crate::indexed_db_bindings::idb_value_to_boa(value, &mut self.context) {
                    Ok(v) => v,
                    Err(_) => return false,
                }
            }
            None => BoaValue::null(),
        };
        if event_obj
            .set(JsString::from("__state"), boa_state, false, &mut self.context)
            .is_err()
        {
            return false;
        }
        let result = crate::events::dispatch_event_at_window(
            &mut self.context,
            &self.state,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// Dispatch a `hashchange` event at the window (M102) with
    /// `event.oldURL` / `event.newURL` = the full href forms
    /// (fragment included). Plain `Event`, not cancelable, does
    /// not bubble — the `popstate` pattern (M57): no
    /// `HashChangeEvent` constructor exists, so the payload
    /// travels as own-properties, exactly like `state` above.
    /// Returns `false` when the event prototype is missing
    /// (never in practice: `install_globals` always installs
    /// it). Callers fire only when the fragment actually
    /// changed; this method itself does not compare URLs.
    pub fn dispatch_hashchange(&mut self, old_url: &str, new_url: &str) -> bool {
        use crate::bindings::{wrap_event, EventState};
        let event_state = Rc::new(RefCell::new(EventState::new(
            "hashchange".to_string(),
            false,
            false,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let event_obj = wrap_event(event_state.clone(), &mut self.context, &self.state);
        if event_obj
            .set(
                JsString::from("__oldURL"),
                BoaValue::from(JsString::from(old_url)),
                false,
                &mut self.context,
            )
            .is_err()
        {
            return false;
        }
        if event_obj
            .set(
                JsString::from("__newURL"),
                BoaValue::from(JsString::from(new_url)),
                false,
                &mut self.context,
            )
            .is_err()
        {
            return false;
        }
        let result = crate::events::dispatch_event_at_window(
            &mut self.context,
            &self.state,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

/// Dispatch a `pagehide` / `pageshow` event at the window
    /// (M181, HTML §7.4.6): a real `PageTransitionEvent` with
    /// `persisted` set by the engine — `true` when the document
    /// enters / leaves the bfcache, `false` on a fresh load or
    /// a non-parked departure. Neither bubbles nor is
    /// cancelable. `onpagehide` / `onpageshow` fire through the
    /// window handler table like every window event.
    pub fn dispatch_page_transition(&mut self, kind: &str, persisted: bool) -> bool {
        use crate::bindings::{wrap_page_transition_event, EventState};
        let event_state = Rc::new(RefCell::new(EventState::new(
            kind.to_string(),
            false,
            false,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let event_obj = wrap_page_transition_event(
            event_state.clone(),
            persisted,
            &mut self.context,
            &self.state,
        );
        let result = crate::events::dispatch_event_at_window(
            &mut self.context,
            &self.state,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// Dispatch a `DOMContentLoaded` event at the document
    /// (M110): bubbles to the window (spec §1), so a document
    /// listener runs at the target phase and a window listener
    /// runs in the bubble phase of the same walk. Callers fire
    /// this AFTER `run_scripts()` (the deferred dispatch — a
    /// step-3 dispatch would fire into an empty room, since page
    /// scripts register their listeners at step 5). `readyState`
    /// is `"interactive"` while it runs.
    pub fn dispatch_dom_content_loaded(&mut self) -> bool {
        use crate::bindings::{wrap_event, EventState};
        let event_state = Rc::new(RefCell::new(EventState::new(
            "DOMContentLoaded".to_string(),
            true,
            false,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let event_obj = wrap_event(event_state.clone(), &mut self.context, &self.state);
        let root = self.state.borrow().shared.borrow().document_root.clone();
        let result = crate::events::dispatch_event_at_node(
            &mut self.context,
            &self.state,
            &root,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// Dispatch a `load` event at the window (M110): does not
    /// bubble (spec §1). `readyState` is `"complete"` while it
    /// runs. M119: there is ONE shared `load` slot — the
    /// `<body>` element's `onload` (attribute or IDL) IS
    /// `window.onload`, compiled into the window slot by the
    /// sync at the top of `dispatch_event_at_window`, and the
    /// handler runs with `this` = the window (WHATWG HTML
    /// §8.1.8.1 example: `<body onload="alert(this)">` →
    /// "[object Window]"). The M110 §2.3 body-onload bridge —
    /// which ran the body's entry separately, with `this` = the
    /// body wrapper, so both handlers fired when both were set
    /// — is DELETED; that was the named §3.4 deviation, now
    /// closed. ONLY the on* entry runs: a body's
    /// `addEventListener("load")` listeners do NOT fire on window
    /// load (the event targets the window and does not bubble).
    pub fn dispatch_load(&mut self) -> bool {
        use crate::bindings::{wrap_event, EventState};
        let event_state = Rc::new(RefCell::new(EventState::new(
            "load".to_string(),
            false,
            false,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let event_obj = wrap_event(event_state.clone(), &mut self.context, &self.state);
        let result = crate::events::dispatch_event_at_window(
            &mut self.context,
            &self.state,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// Engine-driven `load` delivery into THIS (sandbox)
    /// runtime (M119): mirrors `dispatch_load`'s window walk —
    /// the sandbox realm's own `addEventListener("load")` and
    /// `window.onload` entries fire against the sandbox global
    /// — WITHOUT queueing a drain entry (the drain would replay
    /// `load` in main, where it already ran) and WITHOUT any
    /// body-attribute sync (the body's attribute belongs to the
    /// document realm; it lives in main's window slot, not in
    /// any sandbox's). Called by the engine AFTER the main
    /// `dispatch_load`, once per live sandbox runtime, in
    /// `HashMap` order — the realms are independent, so no
    /// cross-realm order is observable. A sandbox `onload` set
    /// AFTER the load never retro-fires: nothing here re-runs
    /// on a later evaluate.
    pub fn dispatch_load_in_sandbox(&mut self) -> bool {
        use crate::bindings::{wrap_event, EventState};
        let event_state = Rc::new(RefCell::new(EventState::new(
            "load".to_string(),
            false,
            false,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let event_obj = wrap_event(event_state.clone(), &mut self.context, &self.state);
        let result = crate::events::dispatch_event_at_window_local(
            &mut self.context,
            &self.state,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// Dispatch a `readystatechange` event at the document
    /// (M110 Tier 2): does not bubble; the target is the
    /// document, so the walk is just the document target phase.
    /// Callers fire this on every readyState change — the
    /// `set_ready_state_for_active_tab` flip points — so the
    /// handler reads the NEW value. `document.onreadystatechange`
    /// (the IDL, installed on the document proto only) runs
    /// through the same `listeners` vec as any other on* handler.
    pub fn dispatch_readystatechange(&mut self) -> bool {
        use crate::bindings::{wrap_event, EventState};
        let event_state = Rc::new(RefCell::new(EventState::new(
            "readystatechange".to_string(),
            false,
            false,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let event_obj = wrap_event(event_state.clone(), &mut self.context, &self.state);
        let root = self.state.borrow().shared.borrow().document_root.clone();
        let result = crate::events::dispatch_event_at_node(
            &mut self.context,
            &self.state,
            &root,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// Dispatch a `TouchEvent` built from `init` through the
    /// unified walk (M40 — the `dispatch_mouse_event` shape, with
    /// the `__touch_event_proto` prototype). The three touch
    /// lists are stored as plain `TouchPoint` data in the shared
    /// `EventState`; the `TouchEvent.prototype` accessors build
    /// fresh `Touch` objects from them on every read, so a
    /// listener sees the touches of the event being dispatched.
    /// Returns `false` when the event was cancelable and its
    /// default was prevented, or when the prototype is missing
    /// (never in practice: `install_globals` always installs it).
    pub fn dispatch_touch_event(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        init: TouchEventInit,
    ) -> bool {
        // M234: trusted activation-triggering input.
        if matches!(event_type, "touchstart" | "touchend") {
            mark_user_activation(&self.state);
        }
        use crate::bindings::{get_from_refs, wrap_event_with_proto, EventState};
        let Some(proto) = get_from_refs(&self.state, "__touch_event_proto", &mut self.context)
            .and_then(|v| v.as_object())
        else {
            return false;
        };
        let mut state = EventState::new(
            event_type.to_string(),
            init.bubbles,
            init.cancelable,
            init.composed,
        );
        state.is_trusted = true;
        state.touch_touches = init.touches;
        state.touch_target_touches = init.target_touches;
        state.touch_changed_touches = init.changed_touches;
        state.touch_alt_key = init.alt_key;
        state.touch_ctrl_key = init.ctrl_key;
        state.touch_meta_key = init.meta_key;
        state.touch_shift_key = init.shift_key;
        let event_state = Rc::new(RefCell::new(state));
        let event_obj = wrap_event_with_proto(
            event_state.clone(),
            &proto,
            &mut self.context,
        );
        let result = crate::events::dispatch_event_at_node(
            &mut self.context,
            &self.state,
            target,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// Dispatch a `KeyboardEvent` built from `init` through the
    /// unified walk (M38 — the `dispatch_mouse_event` shape, with
    /// the `__keyboard_event_proto` prototype). Returns `false`
    /// when the event was cancelable and its default was
    /// prevented, or when the prototype is missing (never in
    /// practice: `install_globals` always installs it).
    pub(crate) fn dispatch_keyboard_event(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        init: KeyboardEventInit,
    ) -> bool {
        use crate::bindings::{get_from_refs, wrap_event_with_proto, EventState};
        let Some(proto) = get_from_refs(&self.state, "__keyboard_event_proto", &mut self.context)
            .and_then(|v| v.as_object())
        else {
            return false;
        };
        let mut state = EventState::new(
            event_type.to_string(),
            init.bubbles,
            init.cancelable,
            init.composed,
        );
        state.is_trusted = true;
        state.keyboard_key = init.key;
        state.keyboard_code = init.code;
        state.keyboard_key_code = init.key_code;
        state.keyboard_char_code = init.char_code;
        state.keyboard_location = init.location;
        state.keyboard_repeat = init.repeat;
        state.keyboard_ctrl = init.ctrl;
        state.keyboard_shift = init.shift;
        state.keyboard_alt = init.alt;
        state.keyboard_meta = init.meta;
        let event_state = Rc::new(RefCell::new(state));
        let event_obj = wrap_event_with_proto(event_state.clone(), &proto, &mut self.context);
        let result = crate::events::dispatch_event_at_node(
            &mut self.context,
            &self.state,
            target,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// Dispatch an `InputEvent` built from `init` through the
    /// unified walk (M38 — same shape as
    /// `dispatch_keyboard_event`, with the
    /// `__input_event_proto` prototype).
    pub(crate) fn dispatch_input_event(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        init: InputEventInit,
    ) -> bool {
        use crate::bindings::{get_from_refs, wrap_event_with_proto, EventState};
        let Some(proto) = get_from_refs(&self.state, "__input_event_proto", &mut self.context)
            .and_then(|v| v.as_object())
        else {
            return false;
        };
        let mut state = EventState::new(
            event_type.to_string(),
            init.bubbles,
            init.cancelable,
            init.composed,
        );
        state.is_trusted = true;
        state.input_data = init.data;
        state.input_type = init.input_type;
        state.input_composing = init.is_composing;
        let event_state = Rc::new(RefCell::new(state));
        let event_obj = wrap_event_with_proto(event_state.clone(), &proto, &mut self.context);
        let result = crate::events::dispatch_event_at_node(
            &mut self.context,
            &self.state,
            target,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// The editable target for text insertion: the focused
    /// element when it is an `<input>` / `<textarea>` still in
    /// the document, else `None` (typing with the body focused
    /// inserts nothing — Chrome).
    pub(crate) fn editable_target(&self) -> Option<NodeRef> {
        let target = self.state.borrow().shared.borrow().active_element.clone()?;
        if crate::bindings::is_input_or_textarea(&target)
            && crate::bindings::is_connected_node(&target)
        {
            Some(target)
        } else {
            None
        }
    }


    /// M236: contenteditable host of the focused element
    /// (nearest ancestor-or-self with contenteditable !=
    /// "false"; a "false" island stops the walk).
    pub(crate) fn contenteditable_host(&self) -> Option<NodeRef> {
        let mut current = self.state.borrow().shared.borrow().active_element.clone()?;
        loop {
            let value = current
                .borrow()
                .get_attribute("contenteditable")
                .map(|v| v.to_string());
            if let Some(value) = value {
                if value.eq_ignore_ascii_case("false") {
                    return None;
                }
                return Some(current);
            }
            current = veyra_dom::parent_node(&current)?;
        }
    }

    /// M236 select-all (Ctrl/Cmd+A): selectstart (cancelable,
    /// bubbles) on the target, then select the input value /
    /// contenteditable host children / body children.
    pub(crate) fn select_all(&mut self, target: &NodeRef) {
        use crate::bindings::{ensure_input_state, set_input_state};
        let not_prevented = crate::events::dispatch_js_event(
            &mut self.context, &self.state, target, "selectstart", true, true,
        );
        if !not_prevented {
            return;
        }
        if let Some(editable) = self.editable_target() {
            let mut state = ensure_input_state(&editable, &self.state);
            state.selection_start = 0;
            state.selection_end = state.value.chars().count();
            state.anchor = 0;
            state.selection_direction = "forward".to_string();
            set_input_state(&editable, &self.state, state);
            crate::selection::queue_selectionchange(&self.state);
            return;
        }
        let host = self.contenteditable_host().unwrap_or_else(|| target.clone());
        let len = veyra_dom::live_range::boundary_length(&host);
        crate::selection::set_selection(
            &self.state,
            Some(veyra_dom::live_range::new_live_range(host.clone(), 0, host, len)),
            false,
        );
    }

    /// M236 contenteditable caret positions: (text node,
    /// UTF-16 offset) at every char boundary in the host, in
    /// document order. Empty host: one (host, 0) position.
    pub(crate) fn caret_positions(host: &NodeRef) -> Vec<(NodeRef, usize)> {
        let mut positions = Vec::new();
        for node in veyra_dom::descendants_inclusive(host) {
            if let veyra_dom::NodeKind::Text(data) = &node.borrow().kind {
                let mut offset = 0;
                positions.push((node.clone(), 0));
                for c in data.chars() {
                    offset += c.len_utf16();
                    positions.push((node.clone(), offset));
                }
            }
        }
        if positions.is_empty() {
            positions.push((host.clone(), 0));
        }
        positions
    }

    /// M236: move/extend the contenteditable caret by one
    /// char position (ArrowLeft/Right/Home/End basics).
    pub(crate) fn contenteditable_caret(&mut self, host: &NodeRef, key: &str, shift: bool) {
        let positions = Self::caret_positions(host);
        let current = crate::selection::current_range(&self.state);
        let backward = self.state.borrow().selection_backward.get();
        let (anchor, focus) = match &current {
            Some(range) => {
                let r = range.borrow();
                if backward {
                    ((r.end.clone(), r.end_offset), (r.start.clone(), r.start_offset))
                } else {
                    ((r.start.clone(), r.start_offset), (r.end.clone(), r.end_offset))
                }
            }
            None => (positions[0].clone(), positions[0].clone()),
        };
        let focus_index = positions
            .iter()
            .position(|(n, o)| Rc::ptr_eq(n, &focus.0) && *o == focus.1)
            .unwrap_or(0);
        let collapsed = anchor.1 == focus.1 && Rc::ptr_eq(&anchor.0, &focus.0);
        let new_focus = match key {
            "ArrowLeft" => {
                if shift {
                    positions[focus_index.saturating_sub(1)].clone()
                } else if !collapsed {
                    // Collapse to the selection start.
                    let r = current.as_ref().unwrap().borrow();
                    (r.start.clone(), r.start_offset)
                } else {
                    positions[focus_index.saturating_sub(1)].clone()
                }
            }
            "ArrowRight" => {
                if shift {
                    positions[(focus_index + 1).min(positions.len() - 1)].clone()
                } else if !collapsed {
                    let r = current.as_ref().unwrap().borrow();
                    (r.end.clone(), r.end_offset)
                } else {
                    positions[(focus_index + 1).min(positions.len() - 1)].clone()
                }
            }
            "Home" => positions[0].clone(),
            "End" => positions[positions.len() - 1].clone(),
            _ => return,
        };
        if shift {
            let new_backward = crate::range::compare_points(
                &anchor.0, anchor.1, &new_focus.0, new_focus.1,
            ) > 0;
            let range = if new_backward {
                veyra_dom::live_range::new_live_range(
                    new_focus.0, new_focus.1, anchor.0, anchor.1,
                )
            } else {
                veyra_dom::live_range::new_live_range(
                    anchor.0, anchor.1, new_focus.0, new_focus.1,
                )
            };
            crate::selection::set_selection(&self.state, Some(range), new_backward);
        } else {
            crate::selection::set_selection(
                &self.state,
                Some(veyra_dom::live_range::new_live_range(
                    new_focus.0.clone(), new_focus.1, new_focus.0, new_focus.1,
                )),
                false,
            );
        }
    }

    /// M236: insert text at the contenteditable caret
    /// (replacing the selection), beforeinput/input on host.
    pub(crate) fn contenteditable_insert(&mut self, host: &NodeRef, text: &str, input_type: &str) {
        let prevented = !self.dispatch_input_event(
            host,
            "beforeinput",
            InputEventInit {
                cancelable: true,
                data: if input_type == "insertText" {
                    Some(text.to_string())
                } else {
                    None
                },
                input_type: input_type.to_string(),
                ..InputEventInit::default()
            },
        );
        if prevented {
            return;
        }
        // Delete the current selection contents first.
        if let Some(range) = crate::selection::current_range(&self.state) {
            let collapsed = {
                let r = range.borrow();
                Rc::ptr_eq(&r.start, &r.end) && r.start_offset == r.end_offset
            };
            if !collapsed {
                crate::selection::delete_range_contents(&mut self.context, &self.state, &range);
            }
        }
        let caret = crate::selection::current_range(&self.state)
            .map(|range| {
                let r = range.borrow();
                (r.start.clone(), r.start_offset)
            })
            .unwrap_or_else(|| (host.clone(), 0));
        let (node, offset) = caret;
        let new_offset = offset + veyra_dom::live_range::utf16_len(text);
        if matches!(node.borrow().kind, veyra_dom::NodeKind::Text(_)) {
            veyra_dom::live_range::on_replace_data(
                &node,
                offset,
                0,
                veyra_dom::live_range::utf16_len(text),
            );
            if let veyra_dom::NodeKind::Text(data) = &mut node.borrow_mut().kind {
                let head = veyra_dom::live_range::slice_utf16(data, 0, offset);
                let tail = veyra_dom::live_range::slice_utf16(data, offset, usize::MAX);
                *data = format!("{head}{text}{tail}");
            }
            crate::selection::set_selection(
                &self.state,
                Some(veyra_dom::live_range::new_live_range(
                    node.clone(), new_offset, node, new_offset,
                )),
                false,
            );
        } else {
            // Caret on an element boundary: insert a text node.
            let text_node = veyra_dom::Node::text(text);
            let reference = node.borrow().children.get(offset).cloned();
            let _ = veyra_dom::insert_before(&node, text_node.clone(), reference.as_ref());
            let len = veyra_dom::live_range::utf16_len(text);
            crate::selection::set_selection(
                &self.state,
                Some(veyra_dom::live_range::new_live_range(
                    text_node.clone(), len, text_node, len,
                )),
                false,
            );
        }
        crate::bindings::mark_mutated(&self.state);
        self.dispatch_input_event(
            host,
            "input",
            InputEventInit {
                data: if input_type == "insertText" {
                    Some(text.to_string())
                } else {
                    None
                },
                input_type: input_type.to_string(),
                ..InputEventInit::default()
            },
        );
    }

    /// M236: Backspace/Delete in contenteditable.
    pub(crate) fn contenteditable_delete(&mut self, host: &NodeRef, backward: bool) {
        let input_type = if backward {
            "deleteContentBackward"
        } else {
            "deleteContentForward"
        };
        let prevented = !self.dispatch_input_event(
            host,
            "beforeinput",
            InputEventInit {
                cancelable: true,
                input_type: input_type.to_string(),
                ..InputEventInit::default()
            },
        );
        if prevented {
            return;
        }
        if let Some(range) = crate::selection::current_range(&self.state) {
            let collapsed = {
                let r = range.borrow();
                Rc::ptr_eq(&r.start, &r.end) && r.start_offset == r.end_offset
            };
            if collapsed {
                // Extend one char in the delete direction.
                self.contenteditable_caret(
                    host,
                    if backward { "ArrowLeft" } else { "ArrowRight" },
                    true,
                );
            }
            if let Some(range) = crate::selection::current_range(&self.state) {
                let still_collapsed = {
                    let r = range.borrow();
                    Rc::ptr_eq(&r.start, &r.end) && r.start_offset == r.end_offset
                };
                if !still_collapsed {
                    crate::selection::delete_range_contents(
                        &mut self.context,
                        &self.state,
                        &range,
                    );
                    crate::bindings::mark_mutated(&self.state);
                    self.dispatch_input_event(
                        host,
                        "input",
                        InputEventInit {
                            input_type: input_type.to_string(),
                            ..InputEventInit::default()
                        },
                    );
                }
            }
        }
    }

    /// The key-event target: the focused element (any kind), or
    /// `<body>` when nothing is focused (the document root when
    /// there is no body).
    pub(crate) fn key_target(&self) -> Option<NodeRef> {
        if let Some(target) = self.state.borrow().shared.borrow().active_element.clone() {
            if crate::bindings::is_connected_node(&target) {
                return Some(target);
            }
        }
        let root = self.state.borrow().shared.borrow().document_root.clone();
        let body = get_elements_by_tag_name(&root, "body").into_iter().next();
        Some(body.unwrap_or(root))
    }

    /// Insert `text` at the caret of the focused editable
    /// element (CDP `Input.insertText`): `beforeinput`
    /// (`inputType: "insertText"`, cancelable) → replace the
    /// selection → `input`. Returns `false` (and inserts
    /// nothing) when there is no editable target or
    /// `beforeinput` was prevented.
    pub fn insert_text(&mut self, text: &str) -> bool {
        use crate::bindings::{ensure_input_state, set_input_state};
        let Some(target) = self.editable_target() else {
            return false;
        };
        let prevented = !self.dispatch_input_event(
            &target,
            "beforeinput",
            InputEventInit {
                cancelable: true,
                data: Some(text.to_string()),
                input_type: "insertText".to_string(),
                ..InputEventInit::default()
            },
        );
        if prevented {
            return false;
        }
        let mut state = ensure_input_state(&target, &self.state);
        replace_selection(&mut state, text);
        set_input_state(&target, &self.state, state);
        self.dispatch_input_event(
            &target,
            "input",
            InputEventInit {
                data: Some(text.to_string()),
                input_type: "insertText".to_string(),
                ..InputEventInit::default()
            },
        );
        true
    }

    /// Dispatch a CDP key event (M38): `keyDown` / `rawKeyDown`
    /// / `keyUp` / `char`. The CDP `modifiers` mask decodes as
    /// 1=Alt, 2=Ctrl, 4=Meta, 8=Shift. The sequence mirrors
    /// Chrome: `keydown` → (modifier keys stop here) →
    /// `keypress` for printable chars and Enter → `beforeinput`
    /// → edit → `input`; Backspace/Delete edit through
    /// `beforeinput` (`deleteContentBackward` /
    /// `deleteContentForward`); arrows/Home/End move the caret
    /// (Shift extends the selection); `Enter` in a
    /// single-line input, `Escape`, F-keys and friends dispatch
    /// `keydown` only — M227 Tab traverses focus, no form submit
    /// (plan §8). `char` inserts text without a key event.
    /// `keyCode` comes from the driver's
    /// `windowsVirtualKeyCode` — Veyra has no keyboard layout
    /// table of its own.
    pub fn dispatch_key_event(
        &mut self,
        kind: KeyEventKind,
        key: &str,
        code: &str,
        text: &str,
        vk_code: i32,
        location: i32,
        modifiers: u32,
    ) {
        use crate::bindings::{ensure_input_state, set_input_state};
        // M234: trusted activation-triggering input.
        if kind == KeyEventKind::KeyDown {
            mark_user_activation(&self.state);
        }
        if kind == KeyEventKind::Char {
            self.insert_text(text);
            return;
        }
        let Some(target) = self.key_target() else {
            return;
        };
        // M67: Shift applies to a single lowercase ASCII letter
        // the way Chrome does — `Shift` + `a` reports key "A"
        // and inserts "A" (the BiDi Gate 1 step 10 pin; the
        // same gap existed on the CDP path, ungated since
        // M38). The condition `text == key` keeps it to a
        // printable letter the caller did not already shift;
        // digits/punctuation shift mapping is a follow-up.
        let mut key_buf: Option<String> = None;
        let mut text_buf: Option<String> = None;
        if modifiers & 8 != 0 && text == key {
            if let Some(c) = key
                .chars()
                .next()
                .filter(|_| key.chars().count() == 1)
            {
                if c.is_ascii_lowercase() {
                    let up = c.to_ascii_uppercase().to_string();
                    key_buf = Some(up.clone());
                    text_buf = Some(up);
                }
            }
        }
        let key = key_buf.as_deref().unwrap_or(key);
        let text = text_buf.as_deref().unwrap_or(text);
        let base = KeyboardEventInit {
            key: key.to_string(),
            code: code.to_string(),
            key_code: vk_code,
            location,
            ctrl: modifiers & 2 != 0,
            shift: modifiers & 8 != 0,
            alt: modifiers & 1 != 0,
            meta: modifiers & 4 != 0,
            ..KeyboardEventInit::default()
        };
        if kind == KeyEventKind::KeyUp {
            self.dispatch_keyboard_event(&target, "keyup", base);
            return;
        }
        // keyDown / rawKeyDown.
        let prevented = !self.dispatch_keyboard_event(&target, "keydown", base.clone());
        if prevented {
            // A prevented `keydown` suppresses the keypress and
            // the default action (no insertion / deletion).
            return;
        }
        if matches!(key, "Shift" | "Control" | "Alt" | "Meta") {
            return;
        }
        // M227: Tab sequential focus navigation, trapped inside
        // the topmost modal when one is open (inert background).
        if key == "Tab" {
            let root = match crate::dialog_bindings::topmost_modal(&self.state) {
                Some(modal) => modal,
                None => self.state.borrow().shared.borrow().document_root.clone(),
            };
            let list = crate::dialog_bindings::sequential_focusables(&root);
            if !list.is_empty() {
                let current = self.state.borrow().shared.borrow().active_element.clone();
                let pos = current.and_then(|c| list.iter().position(|n| std::rc::Rc::ptr_eq(n, &c)));
                let next = match (pos, base.shift) {
                    (Some(i), false) => (i + 1) % list.len(),
                    (Some(i), true) => (i + list.len() - 1) % list.len(),
                    (None, false) => 0,
                    (None, true) => list.len() - 1,
                };
                crate::bindings::focus_element_visible(
                    &self.state,
                    &list[next].clone(),
                    &mut self.context,
                    Some(true),
                );
            }
            return;
        }
        // M222/M262: Escape closes the topmost top-layer
        // element: an auto/hint popover above the topmost
        // modal closes first; else the modal dialog through
        // the cancelable `cancel` event (spec close watcher).
        if key == "Escape" {
            // M263: fullscreen exits on Esc when it is the
            // topmost top-layer element.
            if let Some(fs) = crate::document_batch::topmost_fullscreen(&self.state) {
                let fs_seq = fs.borrow().fullscreen_top_seq;
                let pop_seq = crate::document_batch::topmost_popover(&self.state)
                    .map(|p| p.borrow().popover_top_seq).unwrap_or(0);
                let modal_seq2 = crate::dialog_bindings::topmost_modal(&self.state)
                    .map(|d| d.borrow().dialog_top_seq).unwrap_or(0);
                if fs_seq >= pop_seq && fs_seq >= modal_seq2 {
                    crate::document_batch::fullscreen_exit(&self.state);
                    return;
                }
            }
            let pop = crate::document_batch::topmost_popover(&self.state)
                .filter(|p| crate::document_batch::popover_kind(p) != Some("manual"));
            let modal_seq = crate::dialog_bindings::topmost_modal(&self.state)
                .map(|d| d.borrow().dialog_top_seq)
                .unwrap_or(0);
            if let Some(pop) = pop.filter(|p| p.borrow().popover_top_seq > modal_seq) {
                crate::document_batch::popover_hide(&pop, &self.state, &mut self.context);
            } else if let Some(dialog) = crate::dialog_bindings::topmost_modal(&self.state) {
                let not_prevented = crate::events::dispatch_js_event(
                    &mut self.context, &self.state, &dialog, "cancel", false, true,
                );
                if not_prevented {
                    crate::dialog_bindings::close_dialog(
                        &mut self.context, &self.state, &dialog, None,
                    );
                }
            }
            return;
        }
        // M236: Ctrl/Cmd+A select-all (input value,
        // contenteditable host, or body) with selectstart.
        if (base.ctrl || base.meta) && !base.alt && key.eq_ignore_ascii_case("a") {
            self.select_all(&target);
            return;
        }
        let editable = self.editable_target();
        let is_textarea = editable
            .as_ref()
            .map(|n| n.borrow().tag_name_lower().as_deref() == Some("textarea"))
            .unwrap_or(false);
        if key == "Enter" {
            // `keypress` (charCode 13) fires for Enter; the edit
            // is `insertLineBreak` in a textarea. In a
            // single-line input the M38 no-submit branch is
            // closed by M66: a prevented keypress submits
            // nothing, otherwise the implicit-submission rule
            // runs (the M38 "(plan §8)" follow-up).
            let mut press = base.clone();
            press.char_code = 13;
            let press_prevented = !self.dispatch_keyboard_event(&target, "keypress", press);
            let Some(editable) = editable else {
                if let Some(host) = self.contenteditable_host() {
                    self.contenteditable_insert(&host, "\n", "insertLineBreak");
                }
                return;
            };
            if !is_textarea {
                if !press_prevented {
                    crate::form::implicit_submit(&mut self.context, &self.state, &editable);
                }
                return;
            }
            let prevented = !self.dispatch_input_event(
                &editable,
                "beforeinput",
                InputEventInit {
                    cancelable: true,
                    input_type: "insertLineBreak".to_string(),
                    ..InputEventInit::default()
                },
            );
            if prevented {
                return;
            }
            veyra_dom::validity::mark_user_interacted(&editable);
            let mut state = ensure_input_state(&editable, &self.state);
            replace_selection(&mut state, "\n");
            set_input_state(&editable, &self.state, state);
            self.dispatch_input_event(
                &editable,
                "input",
                InputEventInit {
                    input_type: "insertLineBreak".to_string(),
                    ..InputEventInit::default()
                },
            );
            return;
        }
        if key == "Backspace" || key == "Delete" {
            let Some(editable) = editable else {
                if let Some(host) = self.contenteditable_host() {
                    self.contenteditable_delete(&host, key == "Backspace");
                }
                return;
            };
            let input_type = if key == "Backspace" {
                "deleteContentBackward"
            } else {
                "deleteContentForward"
            };
            let prevented = !self.dispatch_input_event(
                &editable,
                "beforeinput",
                InputEventInit {
                    cancelable: true,
                    input_type: input_type.to_string(),
                    ..InputEventInit::default()
                },
            );
            if prevented {
                return;
            }
            veyra_dom::validity::mark_user_interacted(&editable);
            let mut state = ensure_input_state(&editable, &self.state);
            let deleted = delete_selection_or_char(&mut state, key == "Backspace");
            if !deleted {
                return;
            }
            set_input_state(&editable, &self.state, state);
            self.dispatch_input_event(
                &editable,
                "input",
                InputEventInit {
                    input_type: input_type.to_string(),
                    ..InputEventInit::default()
                },
            );
            return;
        }
        if matches!(
            key,
            "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" | "Home" | "End"
        ) {
            let Some(editable) = editable else {
                if let Some(host) = self.contenteditable_host() {
                    self.contenteditable_caret(&host, key, base.shift);
                }
                return;
            };
            let mut state = ensure_input_state(&editable, &self.state);
            move_caret(&mut state, key, base.shift, is_textarea);
            set_input_state(&editable, &self.state, state);
            crate::selection::queue_selectionchange(&self.state);
            return;
        }
        if !text.is_empty() {
            // One printable char: `keypress` (charCode = the
            // code point), then `beforeinput` → insert → `input`
            // on an editable target; on a non-editable target
            // the keypress is the whole story.
            let mut press = base.clone();
            press.char_code = text.chars().next().map(|c| c as i32).unwrap_or(0);
            self.dispatch_keyboard_event(&target, "keypress", press);
            let Some(editable) = editable else {
                if let Some(host) = self.contenteditable_host() {
                    if !base.ctrl && !base.meta {
                        self.contenteditable_insert(&host, text, "insertText");
                    }
                }
                return;
            };
            let prevented = !self.dispatch_input_event(
                &editable,
                "beforeinput",
                InputEventInit {
                    cancelable: true,
                    data: Some(text.to_string()),
                    input_type: "insertText".to_string(),
                    ..InputEventInit::default()
                },
            );
            if prevented {
                return;
            }
            veyra_dom::validity::mark_user_interacted(&editable);
            let mut state = ensure_input_state(&editable, &self.state);
            replace_selection(&mut state, text);
            set_input_state(&editable, &self.state, state);
            self.dispatch_input_event(
                &editable,
                "input",
                InputEventInit {
                    data: Some(text.to_string()),
                    input_type: "insertText".to_string(),
                    ..InputEventInit::default()
                },
            );
            return;
        }
        // Escape handled above; F-keys etc: keydown only.
    }

    /// Convert a Boa value to the host `JsValue`. Objects (including
    /// functions) get a fresh opaque id and are rooted in
    /// `__veyra_refs` so the id stays valid; M214 BigInt keeps
    /// its decimal string; Symbol is stringified.
    pub(crate) fn boa_to_host(&mut self, value: BoaValue) -> JsValue {
        if value.is_undefined() {
            return JsValue::Undefined;
        }
        if value.is_null() {
            return JsValue::Null;
        }
        if let Some(b) = value.as_boolean() {
            return JsValue::Bool(b);
        }
        if let Some(n) = value.as_number() {
            return JsValue::Number(n);
        }
        if let Some(s) = value.as_string() {
            return JsValue::String(s.to_std_string_lossy());
        }
        if let Some(big) = value.as_bigint() {
            return JsValue::BigInt(big.to_string());
        }
        if let Some(obj) = value.as_object() {
            let id = {
                let borrowed = self.state.borrow();
                let mut shared = borrowed.shared.borrow_mut();
                let id = shared.next_ref_id;
                shared.next_ref_id += 1;
                id
            };
            crate::bindings::store_in_refs(
                &self.state,
                &format!("__obj_{id}"),
                BoaValue::from(obj.clone()),
                &mut self.context,
            );
            return JsValue::Object(id);
        }
        // Symbol and anything else: stringify.
        match value.to_string(&mut self.context) {
            Ok(s) => JsValue::String(s.to_std_string_lossy()),
            Err(_) => JsValue::Undefined,
        }
    }
}

