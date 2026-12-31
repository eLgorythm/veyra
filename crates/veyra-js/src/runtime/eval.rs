use super::*;

#[cfg(feature = "js")]
impl BoaRuntime {
    /// Create a runtime bound to `document` and install the Veyra
    /// bindings (`window`/`document`/`console`/timers/`location`).
    /// The `Context` is built with the URL-based
    /// `VeyraModuleLoader` (M10) — `Context::default()` would
    /// install Boa's path-based filesystem loader instead.
    pub fn new(document: &Document) -> Result<Self, JsError> {
        #[cfg(feature = "jit")]
        crate::register_jit_hook();
        let shared = Rc::new(RefCell::new(SharedDocState {
            document_root: document.root.clone(),
            document_url: document.url.clone(),
            ..SharedDocState::default()
        }));
        let state = Rc::new(RefCell::new(HostState::new(shared)));
        // M111 §2.9: this is the document realm — inline (`on*`)
        // handlers compile and run here, never in a sandbox.
        state.borrow_mut().is_document_realm = true;
        let module_loader = Rc::new(crate::loader::VeyraModuleLoader::new(state.clone()));
        let timezone = veyra_core::timezone::new_timezone_cell();
        let mut prof_t = std::time::Instant::now();
        let mut context = Context::builder()
            .module_loader(module_loader.clone())
            .host_hooks(Rc::new(crate::timezone::VeyraHostHooks::new(
                timezone.clone(),
                state.borrow().rejection_tracker.clone(),
            )))
            .build()
            .map_err(|e| boa_error_to_js(&e, None))?;
        crate::bindings::prof_install("boa-context-build", &mut prof_t);
        crate::bindings::install_globals(&mut context, &state)?;
        crate::bindings::prof_install("install-globals-total", &mut prof_t);
        Ok(BoaRuntime {
            context,
            module_loader,
            state,
            timezone,
            console_logs: Vec::new(),
            script_errors: Vec::new(),
        })
    }

    /// Create a sandbox runtime over an EXISTING shared document
    /// (M111): a fresh `Context` (its own global object) + its
    /// own module loader + a fresh per-realm `HostState` pointing
    /// at the same `SharedDocState`. The sandbox global is empty
    /// except the installed bindings — no page globals leak in.
    /// The caller installs the same engine hooks as
    /// `setup_js_for` (they are `Rc` closures over engine state,
    /// realm-independent).
    pub fn new_sandbox(shared: &Rc<RefCell<SharedDocState>>) -> Result<Self, JsError> {
        let state = Rc::new(RefCell::new(HostState::new(shared.clone())));
        let module_loader = Rc::new(crate::loader::VeyraModuleLoader::new(state.clone()));
        let timezone = veyra_core::timezone::new_timezone_cell();
        let mut prof_t = std::time::Instant::now();
        let mut context = Context::builder()
            .module_loader(module_loader.clone())
            .host_hooks(Rc::new(crate::timezone::VeyraHostHooks::new(
                timezone.clone(),
                state.borrow().rejection_tracker.clone(),
            )))
            .build()
            .map_err(|e| boa_error_to_js(&e, None))?;
        crate::bindings::prof_install("boa-context-build", &mut prof_t);
        crate::bindings::install_globals(&mut context, &state)?;
        crate::bindings::prof_install("install-globals-total", &mut prof_t);
        Ok(BoaRuntime {
            context,
            module_loader,
            state,
            timezone,
            console_logs: Vec::new(),
            script_errors: Vec::new(),
        })
    }

    /// Create a runtime with an empty document (for `js-eval`).
    pub fn new_empty() -> Result<Self, JsError> {
        Self::new(&Document::new())
    }

    /// Create a dedicated-worker runtime over an EXISTING shared
    /// document (M120): a fresh `Context` (its own global
    /// object) + its own module loader + a fresh per-realm
    /// `HostState` pointing at the same `SharedDocState` — the
    /// `new_sandbox` shape, but with the WORKER global scope
    /// (`install_worker_globals`) instead of the document
    /// globals: no `window` / `document` / `Element` / DOM at
    /// all, only `self` / `postMessage` / `onmessage` /
    /// `addEventListener("message")` / timers / `console` /
    /// `URL` / `Event` / `MessageEvent` / `crypto` /
    /// `navigator` (M172) / `Headers` (M172) / `close()`.
    /// The engine sets the worker id right after creation
    /// (`set_worker_id`) — until then this runtime's
    /// `worker_id` is `None` and its inbound queue is never
    /// polled. The caller installs NO engine hooks: a worker
    /// has no fetch / module / storage hook in Tier 1 (see
    /// `worker_bindings.rs` for the boundary).
    pub fn new_worker(shared: &Rc<RefCell<SharedDocState>>) -> Result<Self, JsError> {
        let state = Rc::new(RefCell::new(HostState::new(shared.clone())));
        // M173: the worker loader never consults the document's
        // import map (HTML §8.1.5.1 step 5 — a worker's import
        // map is empty); URL-like imports still resolve through
        // the shared fetch hook.
        let module_loader = Rc::new(crate::loader::VeyraModuleLoader::new_worker(state.clone()));
        let timezone = veyra_core::timezone::new_timezone_cell();
        let mut context = Context::builder()
            .module_loader(module_loader.clone())
            .host_hooks(Rc::new(crate::timezone::VeyraHostHooks::new(
                timezone.clone(),
                state.borrow().rejection_tracker.clone(),
            )))
            .build()
            .map_err(|e| boa_error_to_js(&e, None))?;
        crate::worker_bindings::install_worker_globals(&mut context, &state)?;
        Ok(BoaRuntime {
            context,
            module_loader,
            state,
            timezone,
            console_logs: Vec::new(),
            script_errors: Vec::new(),
        })
    }

    /// M270: service-worker realm for one registration —
    /// worker globals + fetch/Request/Response/caches +
    /// clients/skipWaiting/registration/importScripts.
    pub fn new_service_worker(
        store: &Rc<RefCell<crate::sw_store::SwStore>>,
        context_id: &str,
        reg: &crate::sw_store::SwRegistration,
    ) -> Result<Self, JsError> {
        let shared = Rc::new(RefCell::new(SharedDocState {
            document_url: Some(reg.script_url.clone()),
            ..SharedDocState::default()
        }));
        {
            let mut s = shared.borrow_mut();
            s.sw_store = Some(store.clone());
            s.sw_context = context_id.to_string();
            s.sw_scope = reg.scope.clone();
            s.fetch_hook = store.borrow().network.clone();
            let store_c = store.clone();
            let ctx_c = context_id.to_string();
            s.cache_hook = Some(Rc::new(move |origin: &str| {
                store_c.borrow_mut().cache_storage(&ctx_c, origin)
            }));
        }
        let state = Rc::new(RefCell::new(HostState::new(shared)));
        let module_loader = Rc::new(crate::loader::VeyraModuleLoader::new_worker(state.clone()));
        let timezone = veyra_core::timezone::new_timezone_cell();
        let mut context = Context::builder()
            .module_loader(module_loader.clone())
            .host_hooks(Rc::new(crate::timezone::VeyraHostHooks::new(
                timezone.clone(),
                state.borrow().rejection_tracker.clone(),
            )))
            .build()
            .map_err(|e| boa_error_to_js(&e, None))?;
        crate::worker_bindings::install_worker_globals(&mut context, &state)?;
        // Response/Request protos in refs (cache bindings and
        // build_*_object read them from there).
        let response_proto = crate::bindings::build_response_proto(&mut context, &state)?;
        crate::bindings::store_in_refs(
            &state,
            "__response_proto",
            BoaValue::from(response_proto),
            &mut context,
        );
        let request_proto = crate::request_bindings::build_request_proto(&mut context, &state)?;
        crate::bindings::store_in_refs(
            &state,
            "__request_proto",
            BoaValue::from(request_proto),
            &mut context,
        );
        crate::bindings::install_response(&mut context, &state)?;
        crate::request_bindings::install_request(&mut context, &state)?;
        crate::cache_bindings::install_caches(&mut context, &state)?;
        let headers_proto = crate::headers::build_headers_proto(&mut context, &state)?;
        crate::bindings::store_in_refs(
            &state,
            "__headers_proto",
            BoaValue::from(headers_proto),
            &mut context,
        );
        crate::headers::install_headers(&mut context, &state)?;
        crate::abort_bindings::install_abort_controller(&mut context, &state)?;
        crate::blob_bindings::install_blob(&mut context, &state)?;
        crate::bindings::install_url(&mut context, &state)?;
        crate::bindings::install_fetch(&mut context, &state)?;
        crate::service_worker::install_sw_globals(
            &mut context,
            &state,
            &reg.scope,
            &reg.script_url,
        )?;
        Ok(BoaRuntime {
            context,
            module_loader,
            state,
            timezone,
            console_logs: Vec::new(),
            script_errors: Vec::new(),
        })
    }

    pub(crate) fn context_and_state(
        &mut self,
    ) -> (&mut Context, &Rc<RefCell<HostState>>) {
        (&mut self.context, &self.state)
    }

    /// The engine-assigned worker id of this runtime (M120):
    /// `Some(id)` only for worker runtimes, `None` otherwise.
    /// (The getter / setter live in the shared impl above, next
    /// to the other `take_*` drains, so the stub build shares
    /// them; only the Context-touching methods live here.)

    /// Bind a created engine worker back to its page-side
    /// `Worker` object (M120): look up `__worker_<host_ref>`
    /// in this runtime's refs and store the engine worker id
    /// in its state, so `postMessage` / `terminate()` address
    /// the live worker. No-op when the object is gone (the
    /// page dropped its only reference before the drain).
    pub fn bind_worker(&mut self, host_ref: u64, worker_id: u64) {
        crate::worker_bindings::bind_worker(&mut self.context, &self.state, host_ref, worker_id);
        self.drain_staging();
    }

    /// Does this runtime hold the page-side `Worker` object
    /// `__worker_<host_ref>` (M120)? The engine probes each
    /// runtime of a tab with this to find which realm owns a
    /// `Worker` (a `Worker` can be constructed in ANY realm
    /// of the tab, but its `WorkerAction` carries no realm).
    pub fn has_worker_object(&mut self, host_ref: u64) -> bool {
        crate::worker_bindings::has_worker_object(&mut self.context, &self.state, host_ref)
    }

    /// Drop the still-pending `Create` action for a
    /// page-side `Worker` object (M120): a `terminate()`
    /// before the drain ever ran, so the worker never starts
    /// (no realm, no events). Called by the engine when a
    /// `TerminateHost` action names a `host_ref` with no live
    /// worker.
    pub fn drop_pending_worker_create(&self, host_ref: u64) {
        self.state
            .borrow()
            .shared
            .borrow()
            .worker_actions
            .borrow_mut()
            .retain(|a| !matches!(a, WorkerAction::Create { host_ref: r, .. } if *r == host_ref));
    }

    /// Fail a `Worker` object whose script could not be loaded
    /// (M120): look up `__worker_<host_ref>` and dispatch an
    /// `error` event at it (the script-load failure is an
    /// `error` event on the `Worker`, not a page error — the
    /// worker never started, so there is no realm to report
    /// from). No-op when the object is gone.
    pub fn fail_worker(&mut self, host_ref: u64, message: &str) {
        crate::worker_bindings::fail_worker(&mut self.context, &self.state, host_ref, message);
        self.drain_staging();
    }

    /// Dispatch one worker→page `postMessage` payload at the
    /// page's `Worker` object (M120): look up
    /// `__worker_<host_ref>`, parse the JSON payload, and fire
    /// a `message` event carrying it as `event.data`. The
    /// payload was JSON-stringified on the worker side, so the
    /// parse cannot fail for engine-produced payloads; a
    /// malformed payload is dropped rather than throwing into
    /// the page. No-op when the object is gone.
    pub fn dispatch_worker_message(&mut self, host_ref: u64, value: &crate::indexed_db::IdbValue) {
        crate::worker_bindings::dispatch_worker_message(
            &mut self.context,
            &self.state,
            host_ref,
            value,
        );
        self.drain_staging();
    }

    /// Invoke the worker scope's `onerror` handler for one
    /// newly recorded worker error (M120): the engine diffs
    /// this runtime's `script_errors()` after each tick /
    /// evaluate and calls this per new error, with the error
    /// message as the first argument (the remaining `onerror`
    /// arguments are `undefined` in Tier 1 — no source /
    /// line / column is tracked). A throwing handler records
    /// a script error and never stops the others; no handler
    /// installed is a silent no-op.
    /// Dispatch a worker runtime error at the parent realm's
    /// `Worker` object as an `ErrorEvent` (M221).
    pub fn dispatch_worker_error(
        &mut self,
        host_ref: u64,
        message: &str,
        filename: &str,
        lineno: u32,
        colno: u32,
    ) {
        crate::worker_bindings::dispatch_worker_error(
            &mut self.context,
            &self.state,
            host_ref,
            message,
            filename,
            lineno,
            colno,
        );
        self.drain_staging();
    }

    pub fn call_worker_onerror(&mut self, message: &str) {
        crate::worker_bindings::call_worker_onerror(&mut self.context, &self.state, message);
        self.drain_staging();
    }

    /// M128: report an uncaught page-script error as a window
    /// `error` event (WHATWG HTML §8.1.4.6 "report an exception"):
    /// calls `window.onerror(message, source, lineno, colno,
    /// error)` with five arguments and fires `error` listeners.
    /// `thrown` is the thrown JS value when one exists (the
    /// classic arm's `eval_with_thrown`, the module arm's
    /// rejection reason), else `None` → the 5th argument is
    /// `undefined`. A host `Object` id is resolved synchronously
    /// via `host_to_boa` (the `__veyra_refs` handle
    /// `boa_to_host` wrote); a stale id degrades to `undefined`
    /// rather than erroring. The error was already recorded in
    /// `script_errors` by the eval path before this runs, so
    /// automation `pageerror` / `exceptionDetails` (M96) are
    /// unaffected by anything the handler returns. Called ONLY
    /// from the executor's page-script arms — never from driver
    /// evaluates (Chrome does not fire `window.onerror` for
    /// DevTools evaluate errors).
    pub fn report_window_error(&mut self, err: &JsError, thrown: Option<JsValue>) {
        let thrown_boa = thrown
            .as_ref()
            .and_then(|v| self.host_to_boa(v).ok());
        crate::events::call_window_onerror(&mut self.context, &self.state, err, thrown_boa);
        self.drain_staging();
    }

    /// M96: a throw is recorded in `script_errors` as well as
    /// returned — the drivers surface it via the actor's
    /// per-command diff. (Before M96 the throw was
    /// return-only, so `script.evaluate` throws were invisible
    /// to both drivers.) The executor's classic-script arm
    /// relies on this recording and must not record the same
    /// error a second time.
    pub fn eval(&mut self, source: &str, filename: &str) -> Result<JsValue, JsError> {
        self.eval_with_thrown(source, filename).0
    }

    /// M202: automation evaluate (`<devtools>` filename is
    /// only ever passed by engine evaluate entry points)
    /// runs with CSP-eval privilege, mirroring Chrome's
    /// utility world; page scripts keep the stub.
    pub(crate) fn privileged<T>(&mut self, filename: &str, f: impl FnOnce(&mut Self) -> T) -> T {
        let on = filename == "<devtools>";
        if on { self.set_privileged_eval(true); }
        let out = f(self);
        if on { self.set_privileged_eval(false); }
        out
    }

    pub fn eval_with_thrown(
        &mut self,
        source: &str,
        filename: &str,
    ) -> (Result<JsValue, JsError>, Option<JsValue>) {
        self.privileged(filename, |rt| rt.eval_with_thrown_inner(source, filename))
    }

    pub fn eval_awaited(
        &mut self,
        source: &str,
        filename: &str,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        self.privileged(filename, |rt| rt.eval_awaited_inner(source, filename, wait))
    }

    pub fn eval_awaited_start(
        &mut self,
        source: &str,
        filename: &str,
    ) -> Result<AwaitedStart, JsError> {
        self.privileged(filename, |rt| rt.eval_awaited_start_inner(source, filename))
    }

    pub fn poll_awaited(
        &mut self,
        ref_id: u64,
        filename: &str,
    ) -> Option<Result<JsValue, JsError>> {
        self.privileged(filename, |rt| rt.poll_awaited_inner(ref_id, filename))
    }

    /// `eval`, also returning the value that was thrown (M128).
    /// Boa's `JsError` wraps the thrown value as Opaque
    /// (`as_opaque()`); a native engine error (`TypeError` from
    /// `null.x`) has no thrown JS object, so the second element
    /// is `None` and the caller reports the 5th `window.onerror`
    /// argument as `undefined` — never a fabricated Error object.
    /// The value travels as a host `JsValue`: an object becomes
    /// an opaque `Object` id via the EXISTING `boa_to_host`
    /// `__veyra_refs` handle mechanism (the same one every driver
    /// evaluate uses — not a new retention mechanism), and
    /// `report_window_error` resolves it synchronously back to
    /// the same Boa object in the same call stack.
    pub(crate) fn eval_with_thrown_inner(
        &mut self,
        source: &str,
        filename: &str,
    ) -> (Result<JsValue, JsError>, Option<JsValue>) {
        let result = self.context.eval(
            Source::from_bytes(source).with_path(std::path::Path::new(filename)),
        );
        let outcome = match result {
            Ok(value) => (Ok(self.boa_to_host(value)), None),
            Err(err) => {
                let thrown = err.as_opaque().cloned().map(|v| self.boa_to_host(v));
                let js_err = boa_error_to_js(&err, Some(filename));
                self.state.borrow_mut().errors_staging.push(js_err.clone());
                (Err(js_err), thrown)
            }
        };
        self.drain_staging();
        outcome
    }

    /// `eval`, plus promise settlement (CDP `Runtime.evaluate`
    /// with `awaitPromise: true`, M21). A non-promise completion
    /// value is returned as-is. A promise is drained (microtask
    /// jobs only) until it settles; fulfillment returns the
    /// settled value, rejection returns the reason as a `JsError`.
    /// A promise that waits on a timer or a fetch cannot settle
    /// during evaluate — no tick runs here — and after a bounded
    /// number of drain rounds it errors honestly instead of
    /// hanging: the engine is synchronous and Boa 0.22 has no
    /// interrupt/fuel.
    pub(crate) fn eval_awaited_inner(
        &mut self,
        source: &str,
        filename: &str,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        let result = self.context.eval(
            Source::from_bytes(source).with_path(std::path::Path::new(filename)),
        );
        let outcome = match result {
            Ok(value) => {
                if !value.is_promise() {
                    Ok(self.boa_to_host(value))
                } else {
                    let promise = value
                        .as_promise()
                        .expect("is_promise() checked immediately above");
                    self.await_promise_value(promise, filename, wait)
                }
            }
            Err(err) => {
                // M96: recorded like `eval` (see there).
                let js_err = boa_error_to_js(&err, Some(filename));
                self.state.borrow_mut().errors_staging.push(js_err.clone());
                Err(js_err)
            }
        };
        self.drain_staging();
        outcome
    }

    /// Drain microtask jobs until `promise` settles (at most 10
    /// rounds — one `drain_jobs` runs the whole job queue, so a
    /// microtask-only chain settles in one round; the loop is
    /// belt-and-braces for jobs queued by host hooks during
    /// draining), returning the settled value or the rejection
    /// reason as a `JsError`. Shared by `eval_awaited` and
    /// `call_function_on`. A promise that waits on a timer or a
    /// fetch cannot settle here — no tick runs — and after the
    /// bounded rounds it errors honestly instead of hanging:
    /// the engine is synchronous and Boa 0.22 has no
    /// interrupt/fuel.
    /// Drain microtask jobs until `promise` settles (at most 10
    /// rounds), then return the settled value. Each round ALSO
    /// pumps `tick` (M35) — without it, a promise that waits on
    /// a tick-driven callback can never settle inside one
    /// evaluate, and Playwright's stability await deadlocks:
    ///
    /// - The driver awaits `_checkElementIsStable` inside ONE
    ///   `Runtime.callFunctionOn` (`awaitPromise: true`), and
    ///   the stability promise resolves only when a
    ///   `requestAnimationFrame` callback fires.
    /// - `tick` only runs in the actor loop between commands
    ///   (M32), never during a command — so 10 bare drains
    ///   always errored with "promise did not settle" (proven
    ///   pre-M35 with a `setTimeout` promise probe: the same
    ///   error, while poll-style observation of the timer
    ///   worked).
    /// - Retrying does not help: every retry creates a FRESH
    ///   stability promise, while the callbacks that fire
    ///   during the retry wait fulfill the previous attempt's
    ///   (already dead) promise.
    ///
    /// Pumping `tick` here changes no cadence and adds no
    /// thread: it is the same `tick` the actor loop runs, just
    /// also while blocked waiting for a promise. A callback
    /// with no delay (`requestAnimationFrame`, an already-due
    /// timer) fires within 1–2 rounds; a promise waiting on a
    /// FUTURE timer or a fetch still errors after 10 rounds
    /// (no real-time waiting in this loop), so the documented
    /// "never settles" contract for those is preserved — UNLESS
    /// the caller passes `wait: Some(bound)` (M105, BiDi
    /// only): then, after the 10 fast rounds, the loop sleeps
    /// in ~5 ms slices, re-reading `Instant::now()` every
    /// slice (a single captured `now` would never advance the
    /// timers) and pumping `drain_jobs` + `tick` until the
    /// promise settles or the bound elapses. The actor thread
    /// IS blocked during the wait — inherent (the command is
    /// synchronous on the EngineActor thread; nothing else runs
    /// on it during a command anyway). After the bound the
    /// error is the SAME honest string as the fast path, so
    /// both dispatchers keep mapping it to a host error.
    pub(crate) fn await_promise_value(
        &mut self,
        promise: JsPromise,
        filename: &str,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        if let Some(settled) = self.await_promise_fast(&promise, filename) {
            return settled;
        }
        if let Some(bound) = wait {
            let deadline = Instant::now() + bound;
            while matches!(promise.state(), PromiseState::Pending) {
                if Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
                let _ = self.drain_jobs();
                let _ = self.tick(Instant::now());
            }
            if let Some(settled) = self.settle_if_done(&promise, filename) {
                return settled;
            }
        }
        Err(JsError::new(
            "promise did not settle after draining jobs",
        )
        .with_filename(filename))
    }

    /// The fast rounds of `await_promise_value`, shared with the
    /// split await API (M111 §2.9): up to 10 rounds of
    /// `drain_jobs` + `tick` (the M35 pump). Returns
    /// `Some(settled)` when the promise settled during the rounds,
    /// `None` while it is still pending.
    pub(crate) fn await_promise_fast(
        &mut self,
        promise: &JsPromise,
        filename: &str,
    ) -> Option<Result<JsValue, JsError>> {
        // M208: while an async fetch/XHR is in flight the
        // promise has real work behind it — keep pumping
        // (1 ms naps, ~10 s bound) instead of fast-erroring.
        // A promise pending with nothing in flight keeps the
        // old 10-round fast path exactly.
        for round in 0..10_000 {
            if !matches!(promise.state(), PromiseState::Pending) {
                break;
            }
            if round >= 10 && self.state.borrow().pending_async.is_empty() {
                break;
            }
            let _ = self.drain_jobs();
            let _ = self.tick(Instant::now());
            if round >= 10 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.settle_if_done(promise, filename)
    }

    /// Read a promise's settlement, if it has one: fulfillment
    /// converts to a host value, rejection becomes a `JsError`
    /// recorded like `eval` (M96). `None` while pending.
    pub(crate) fn settle_if_done(
        &mut self,
        promise: &JsPromise,
        filename: &str,
    ) -> Option<Result<JsValue, JsError>> {
        match promise.state() {
            PromiseState::Fulfilled(v) => Some(Ok(self.boa_to_host(v))),
            PromiseState::Rejected(reason) => {
                let message = match reason.to_string(&mut self.context) {
                    Ok(s) => s.to_std_string_lossy(),
                    Err(_) => format!("{reason:?}"),
                };
                // M139: a rejection is a JS throw — recorded like
                // `eval`. (A promise that never settles is a host
                // error, not recorded.) The reason's `.stack`
                // carries the throw site when the reason is an
                // Error (see `reason_position`) — before M139
                // this site dropped it and always reported (0,0).
                let (line, column) = self.reason_position(&reason);
                let mut js_err = JsError::new(message).with_filename(filename);
                js_err.line = line;
                js_err.column = column;
                self.state.borrow_mut().errors_staging.push(js_err.clone());
                Some(Err(js_err))
            }
            PromiseState::Pending => None,
        }
    }

    /// Store a still-pending promise in `__veyra_refs` (M111 §2.9)
    /// so the engine can poll it across ticks. Returns the ref id
    /// (the `Pending` half of `AwaitedStart`).
    pub(crate) fn store_pending_promise(&mut self, promise: JsPromise) -> u64 {
        let id = crate::bindings::next_ref_id(&self.state);
        crate::bindings::store_in_refs(
            &self.state,
            &format!("__promise_{id}"),
            BoaValue::from(promise),
            &mut self.context,
        );
        id
    }

    /// Start an awaited evaluation (M111 §2.9): evaluate the
    /// source; a non-promise completion value returns as-is, a
    /// promise runs the fast rounds and comes back `Pending(id)`
    /// when still unsettled (the engine polls it while ticking ALL
    /// runtimes). A throw is recorded like `eval` (M96).
    pub(crate) fn eval_awaited_start_inner(
        &mut self,
        source: &str,
        filename: &str,
    ) -> Result<AwaitedStart, JsError> {
        let result = self.context.eval(
            Source::from_bytes(source).with_path(std::path::Path::new(filename)),
        );
        let outcome = match result {
            Ok(value) => {
                if !value.is_promise() {
                    Ok(AwaitedStart::Settled(self.boa_to_host(value)))
                } else {
                    let promise = value
                        .as_promise()
                        .expect("is_promise() checked immediately above");
                    match self.await_promise_fast(&promise, filename) {
                        Some(settled) => settled.map(AwaitedStart::Settled),
                        None => Ok(AwaitedStart::Pending(self.store_pending_promise(promise))),
                    }
                }
            }
            Err(err) => {
                // M96: recorded like `eval` (see there).
                let js_err = boa_error_to_js(&err, Some(filename));
                self.state.borrow_mut().errors_staging.push(js_err.clone());
                Err(js_err)
            }
        };
        self.drain_staging();
        outcome
    }

    /// Poll a pending awaited promise (M111 §2.9): drain microtask
    /// jobs once (the engine's loop already ticked every runtime,
    /// so no `tick` here) and report the settlement, or `None`
    /// while pending. A settled promise is dropped from
    /// `__veyra_refs`. A missing handle (cancelled, or never
    /// stored) reports the honest "did not settle" error instead
    /// of spinning forever.
    pub(crate) fn poll_awaited_inner(
        &mut self,
        ref_id: u64,
        filename: &str,
    ) -> Option<Result<JsValue, JsError>> {
        let _ = self.drain_jobs();
        let gone = || {
            Some(Err(JsError::new("awaited promise handle is gone").with_filename(filename)))
        };
        let Some(value) = crate::bindings::get_from_refs(
            &self.state,
            &format!("__promise_{ref_id}"),
            &mut self.context,
        ) else {
            return gone();
        };
        let Some(promise) = value.as_promise() else {
            return gone();
        };
        if matches!(promise.state(), PromiseState::Pending) {
            return None;
        }
        crate::bindings::delete_from_refs(
            &self.state,
            &format!("__promise_{ref_id}"),
            &mut self.context,
        );
        self.settle_if_done(&promise, filename)
    }

    /// Drop a pending awaited promise without polling it (M111
    /// §2.9): the engine calls this when the wait bound elapses.
    pub fn cancel_awaited(&mut self, ref_id: u64) {
        crate::bindings::delete_from_refs(
            &self.state,
            &format!("__promise_{ref_id}"),
            &mut self.context,
        );
    }

    /// `callFunctionOn`: evaluate `function_source` as an
    /// expression (parenthesized, so a bare `function ...`
    /// declaration parses as a function expression), resolve
    /// `this` and the arguments, and call it. A non-callable
    /// completion value is a host error, not a panic. A stale
    /// object id errors with Chrome's message ("Could not find
    /// object with given id"). With `await_promise` a promise
    /// result is drained like `eval_awaited`. The function
    /// source and any JSON argument are evaluated in the page's
    /// context (filename `"<devtools>"`); a throw inside the
    /// called function surfaces as its `JsError`, exactly like
    /// `eval`.
    pub fn call_function_on(
        &mut self,
        function_source: &str,
        this_object: Option<JsObjectId>,
        args: &[CallArgument],
        await_promise: bool,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        self.privileged("<devtools>", |rt| {
            rt.call_function_on_priv_inner(
                function_source, this_object, args, await_promise, wait)
        })
    }

    pub fn call_function_on_start(
        &mut self,
        function_source: &str,
        this_object: Option<JsObjectId>,
        args: &[CallArgument],
        await_promise: bool,
    ) -> Result<AwaitedStart, JsError> {
        self.privileged("<devtools>", |rt| {
            rt.call_function_on_start_inner(
                function_source, this_object, args, await_promise)
        })
    }

    pub(crate) fn call_function_on_priv_inner(
        &mut self,
        function_source: &str,
        this_object: Option<JsObjectId>,
        args: &[CallArgument],
        await_promise: bool,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        const FILENAME: &str = "<devtools>";
        let outcome = self.call_function_on_inner(
            function_source,
            this_object,
            args,
            await_promise,
            wait,
            FILENAME,
            false,
        );
        self.drain_staging();
        match outcome {
            Ok(AwaitedStart::Settled(v)) => Ok(v),
            // Unreachable in blocking mode: the inner runs the
            // full wait loop there. Defensive, never silent.
            Ok(AwaitedStart::Pending(_)) => Err(JsError::new(
                "promise did not settle after draining jobs",
            )
            .with_filename(FILENAME)),
            Err(e) => Err(e),
        }
    }

    /// Start an awaited `callFunctionOn` (M111 §2.9): the
    /// `eval_awaited_start` twin — a still-pending promise comes
    /// back as `Pending(id)` for the engine to poll while ticking
    /// ALL runtimes, instead of blocking on this runtime's tick
    /// alone.
    pub(crate) fn call_function_on_start_inner(
        &mut self,
        function_source: &str,
        this_object: Option<JsObjectId>,
        args: &[CallArgument],
        await_promise: bool,
    ) -> Result<AwaitedStart, JsError> {
        const FILENAME: &str = "<devtools>";
        let outcome = self.call_function_on_inner(
            function_source,
            this_object,
            args,
            await_promise,
            None,
            FILENAME,
            true,
        );
        self.drain_staging();
        outcome
    }

    /// M108: call a host value if it is callable, otherwise do
    /// nothing. The BiDi preload-script contract (WD §7.6.2
    /// steps 11-18, "run WebDriver BiDi preload scripts"):
    /// evaluate the declaration as a classic script, and if the
    /// completion value is callable, call it with `this` =
    /// undefined and no arguments. A non-callable completion
    /// value is NOT an error here — unlike the WD's
    /// parenthesized function-body evaluation (step 14 reports a
    /// TypeError), Veyra evaluates the declaration WITHOUT
    /// parens so bare statements keep working (the M96 raw-gate
    /// shape `throw new Error('init-boom')` would be a syntax
    /// error inside parens), and under that model a
    /// non-callable completion value is the normal outcome of a
    /// bare statement (`window.__x = 1;` completes with `1`).
    /// A throw from the call is recorded exactly once, like
    /// `eval` (M96): the caller must not record it again.
    pub fn call_value_if_callable(
        &mut self,
        value: JsValue,
        filename: &str,
    ) -> Result<(), JsError> {
        let boa = match self.host_to_boa(&value) {
            Ok(v) => v,
            Err(err) => {
                // A host value that no longer resolves (the
                // runtime was recreated mid-run) is an error, not
                // a silent skip — recorded like `eval`.
                self.state.borrow_mut().errors_staging.push(err.clone());
                self.drain_staging();
                return Err(err);
            }
        };
        let Some(callable) = boa.as_callable() else {
            return Ok(());
        };
        match callable.call(&BoaValue::undefined(), &[], &mut self.context) {
            Ok(_) => Ok(()),
            Err(err) => {
                // M96: the invocation throw is recorded (see `eval`).
                let js_err = boa_error_to_js(&err, Some(filename));
                self.state.borrow_mut().errors_staging.push(js_err.clone());
                self.drain_staging();
                Err(js_err)
            }
        }
    }

    pub(crate) fn call_function_on_inner(
        &mut self,
        function_source: &str,
        this_object: Option<JsObjectId>,
        args: &[CallArgument],
        await_promise: bool,
        wait: Option<Duration>,
        filename: &str,
        start_only: bool,
    ) -> Result<AwaitedStart, JsError> {
        let wrapped = format!("({function_source})");
        let function = match self.context.eval(
            Source::from_bytes(wrapped.as_str())
                .with_path(std::path::Path::new(filename)),
        ) {
            Ok(f) => f,
            Err(e) => {
                // M96: a syntax error in the driver-supplied
                // declaration is a JS error (the dispatchers map
                // it to `exceptionDetails`, not a host error),
                // so it is recorded like `eval`.
                let js_err = boa_error_to_js(&e, Some(filename));
                self.state.borrow_mut().errors_staging.push(js_err.clone());
                return Err(js_err);
            }
        };
        let callable = match function.as_callable() {
            Some(f) => f,
            None => {
                return Err(JsError::new(
                    "functionDeclaration did not evaluate to a function",
                )
                .with_filename(filename));
            }
        };
        let this = match this_object {
            Some(id) => self.resolve_object(id)?,
            None => BoaValue::undefined(),
        };
        let mut boa_args = Vec::with_capacity(args.len());
        for arg in args {
            let value = match arg {
                CallArgument::Value(v) => self.host_to_boa(v)?,
                CallArgument::ObjectId(id) => self.resolve_object(*id)?,
                CallArgument::NodeSharedId(id) => {
                    return Err(JsError::new(format!(
                        "node sharedId {id:?} must be resolved by the engine before calling into the runtime"
                    )));
                }
                CallArgument::Json(text) => {
                    let wrapped = format!("({text})");
                    match self.context.eval(
                        Source::from_bytes(wrapped.as_str())
                            .with_path(std::path::Path::new(filename)),
                    ) {
                        Ok(v) => v,
                        Err(e) => {
                            // M96: recorded like the
                            // function-source eval above.
                            let js_err = boa_error_to_js(&e, Some(filename));
                            self.state.borrow_mut().errors_staging.push(js_err.clone());
                            return Err(js_err);
                        }
                    }
                }
            };
            boa_args.push(value);
        }
        let result = callable.call(&this, &boa_args, &mut self.context);
        match result {
            Ok(value) => {
                if await_promise && value.is_promise() {
                    let promise = value
                        .as_promise()
                        .expect("is_promise() checked immediately above");
                    if start_only {
                        match self.await_promise_fast(&promise, filename) {
                            Some(settled) => settled.map(AwaitedStart::Settled),
                            None => {
                                Ok(AwaitedStart::Pending(self.store_pending_promise(promise)))
                            }
                        }
                    } else {
                        self.await_promise_value(promise, filename, wait)
                            .map(AwaitedStart::Settled)
                    }
                } else {
                    Ok(AwaitedStart::Settled(self.boa_to_host(value)))
                }
            }
            Err(err) => {
                // M96: the invocation throw is recorded (see `eval`).
                let js_err = boa_error_to_js(&err, Some(filename));
                self.state.borrow_mut().errors_staging.push(js_err.clone());
                Err(js_err)
            }
        }
    }

    /// Serialize a JS object (by its `__veyra_refs` id) to a JSON
    /// value, for BiDi `script.evaluate` / `script.callFunction`
    /// results (M23). Returns `None` when the value is not
    /// JSON-shaped — see `serialize_value` — and the caller falls
    /// back to the handle-only RemoteValue (the M22 behaviour).
    /// `max_depth` is the client's `maxObjectDepth` (`u32::MAX` =
    /// absent = unbounded per the BiDi spec, capped here at
    /// `SERIALIZE_MAX_DEPTH`); 0 serializes nothing, not even the
    /// root object.
    pub fn serialize_object(
        &mut self,
        id: JsObjectId,
        max_depth: u32,
    ) -> Option<SerializedValue> {
        let value = self.resolve_object(id).ok()?;
        let mut budget = SERIALIZE_MAX_NODES;
        self.serialize_value(&value, max_depth.min(SERIALIZE_MAX_DEPTH), &mut budget)
    }

    /// One node of the serialization walk (M214 typed tree).
    /// Primitives map directly (`undefined` and non-finite
    /// numbers become `null`, exactly like `JSON.stringify`;
    /// BigInt keeps its decimal string); symbols, functions,
    /// and any object that is not an array or a plain object
    /// fail the whole walk (`None`).
    pub(crate) fn serialize_value(
        &mut self,
        value: &BoaValue,
        depth: u32,
        budget: &mut usize,
    ) -> Option<SerializedValue> {
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        if value.is_undefined() || value.is_null() {
            return Some(SerializedValue::Null);
        }
        if let Some(b) = value.as_boolean() {
            return Some(SerializedValue::Bool(b));
        }
        if let Some(n) = value.as_number() {
            return Some(if n.is_finite() {
                SerializedValue::Number(n)
            } else {
                SerializedValue::Null
            });
        }
        if let Some(s) = value.as_string() {
            return Some(SerializedValue::String(s.to_std_string_lossy()));
        }
        if let Some(big) = value.as_bigint() {
            return Some(SerializedValue::BigInt(big.to_string()));
        }
        let obj = value.as_object()?;
        if depth == 0 {
            return None;
        }
        self.serialize_object_value(&obj, depth, budget)
    }

    /// Arrays and plain objects only. A plain object is one whose
    /// prototype is the realm's `Object.prototype` (or null, for
    /// `Object.create(null)`): dates, RegExps, Maps/Sets, Errors,
    /// and Veyra's own DOM wrappers all have other prototypes and
    /// fail the walk instead of serializing as a misleading `{}`.
    /// All own string keys are included (enumerability is NOT
    /// filtered — Boa 0.22 exposes no public descriptor query;
    /// for object literals this matches `JSON.stringify` exactly).
    /// A getter that throws fails the whole walk (`None`).
    pub(crate) fn serialize_object_value(
        &mut self,
        obj: &JsObject,
        depth: u32,
        budget: &mut usize,
    ) -> Option<SerializedValue> {
        if obj.is_callable() {
            return None;
        }
        // M58: a `DOMRect` / `DOMRectReadOnly` instance
        // serializes as its `toJSON()` shape — the eight
        // numbers. Its prototype is `DOMRect.prototype`, not
        // `Object.prototype`, so without this branch the walk
        // below would fail and `Runtime.evaluate` with
        // `returnByValue` would read a rect as `undefined`
        // (which is what broke frozen `cdp-raf-rect.mjs`).
        // Chrome serializes DOMRect by value the same way.
        if let Some(data) = obj.downcast_ref::<crate::domrect::DomRectData>() {
            let state = data.state.clone();
            let num = |v: f64| -> SerializedValue {
                if v.is_finite() {
                    SerializedValue::Number(v)
                } else {
                    SerializedValue::Null
                }
            };
            let x = state.x.get();
            let y = state.y.get();
            let width = state.width.get();
            let height = state.height.get();
            return Some(SerializedValue::Object(vec![
                ("x".to_string(), num(x)),
                ("y".to_string(), num(y)),
                ("width".to_string(), num(width)),
                ("height".to_string(), num(height)),
                ("top".to_string(), num(y)),
                ("right".to_string(), num(x + width)),
                ("bottom".to_string(), num(y + height)),
                ("left".to_string(), num(x)),
            ]));
        }
        if obj.is_array() {
            let array = JsArray::from_object(obj.clone()).ok()?;
            let len = array.length(&mut self.context).ok()?;
            let mut items = Vec::with_capacity(len.min(1024) as usize);
            for i in 0..len {
                // The node budget bounds this loop: a sparse
                // 4-billion-length array aborts at 100k nodes
                // instead of walking holes forever.
                let item = obj.get(i as u32, &mut self.context).ok()?;
                items.push(self.serialize_value(&item, depth - 1, budget)?);
            }
            return Some(SerializedValue::Array(items));
        }
        let object_proto = self
            .context
            .intrinsics()
            .constructors()
            .object()
            .prototype();
        match obj.prototype() {
            Some(p) if p != object_proto => return None,
            _ => {}
        }
        let keys = obj.own_property_keys(&mut self.context).ok()?;
        let mut pairs: Vec<(String, SerializedValue)> = Vec::new();
        for key in keys {
            let name = match &key {
                PropertyKey::String(s) => s.to_std_string_lossy(),
                // Canonical numeric keys ("0", "1") arrive as
                // Index keys; JSON names them by their decimal.
                PropertyKey::Index(i) => i.get().to_string(),
                // Symbol keys: skipped, like `JSON.stringify`.
                PropertyKey::Symbol(_) => continue,
            };
            let item = obj.get(key, &mut self.context).ok()?;
            let value = self.serialize_value(&item, depth - 1, budget)?;
            // Duplicate names cannot occur (own keys are
            // unique); keep insertion order for BiDi pairs.
            pairs.push((name, value));
        }
        Some(SerializedValue::Object(pairs))
    }

    /// Resolve a live-object handle back to its stored Boa value
    /// (`__obj_{id}` in `__veyra_refs`, written by
    /// `boa_to_host`). A missing id — the runtime was recreated
    /// by a navigation, or the id was never issued — is Chrome's
    /// error, not a panic and not a fabricated value.
    pub(crate) fn resolve_object(&mut self, id: JsObjectId) -> Result<BoaValue, JsError> {
        // `get_from_refs` returns `Some(undefined)` for a missing
        // key: Boa's `JsObject::get` yields `Ok(undefined)` instead
        // of an error, so "present" must mean "not undefined".
        // Stored refs are always objects (only `boa_to_host`
        // writes `__obj_*` keys), so this cannot misfire on a
        // real handle.
        match crate::bindings::get_from_refs(
            &self.state,
            &format!("__obj_{id}"),
            &mut self.context,
        ) {
            Some(value) if !value.is_undefined() => Ok(value),
            _ => Err(JsError::new("Could not find object with given id")),
        }
    }

    /// A host value back to a Boa value. Objects pass through
    /// their handle (resolved via `resolve_object`); anything
    /// else maps directly.
    pub(crate) fn host_to_boa(&mut self, value: &JsValue) -> Result<BoaValue, JsError> {
        match value {
            JsValue::Undefined => Ok(BoaValue::undefined()),
            JsValue::Null => Ok(BoaValue::null()),
            JsValue::Bool(b) => Ok(BoaValue::from(*b)),
            JsValue::Number(n) => Ok(BoaValue::from(*n)),
            JsValue::String(s) => Ok(BoaValue::from(JsString::from(s.as_str()))),
            JsValue::BigInt(s) => {
                // Parse through Boa's own BigInt constructor so
                // the decimal round-trips exactly.
                let ctor = self
                    .context
                    .global_object()
                    .get(JsString::from("BigInt"), &mut self.context)
                    .map_err(|e| JsError::new(e.to_string()))?;
                let f = ctor
                    .as_object()
                    .ok_or_else(|| JsError::new("BigInt constructor missing"))?;
                f.call(
                    &BoaValue::undefined(),
                    &[BoaValue::from(JsString::from(s.as_str()))],
                    &mut self.context,
                )
                .map_err(|e| JsError::new(e.to_string()))
            }
            JsValue::Object(id) => self.resolve_object(*id),
        }
    }

    /// Whether the live object behind `id` is a DOM node wrapper
    /// (CDP `subtype: "node"`, M27). A stale id is not a node.
    pub fn is_node_object(&mut self, id: JsObjectId) -> bool {
        self.resolve_object(id)
            .map(|v| Self::value_is_node(&v))
            .unwrap_or(false)
    }

    /// True when a `__veyra_refs` entry exists for `id` (M53:
    /// `script.disown` by handle — a known non-node handle is a
    /// mapping-only no-op, an unknown id is `no such handle`).
    pub fn object_exists(&mut self, id: JsObjectId) -> bool {
        self.resolve_object(id).is_ok()
    }

    /// Resolve a `__obj_*` handle to the DOM node it wraps (CDP
    /// DOM domain, M27). Errors when the id is stale or the
    /// object is not a node wrapper.
    pub fn node_for_object_id(&mut self, id: JsObjectId) -> Result<NodeRef, JsError> {
        let value = self.resolve_object(id)?;
        let Some(obj) = value.as_object() else {
            return Err(JsError::new(format!("object {id} is not a DOM node")));
        };
        let Some(data) = obj.downcast_ref::<crate::bindings::NodeData>() else {
            return Err(JsError::new(format!("object {id} is not a DOM node")));
        };
        Ok(data.node.clone())
    }

    /// Get a CDP object id for a DOM node: `wrap_node` (the
    /// wrapper itself is still identity-stable via the wrapper
    /// cache — ONE wrapper per node), then mint a FRESH id via
    /// `next_ref_id` and store the SAME wrapper under
    /// `__obj_{fresh}` (the `boa_to_host` pattern, M34). Every
    /// resolve gets its OWN id, so releasing one handle never
    /// kills another handle to the same node — Chrome mints
    /// fresh per resolve too. The wrapper cache (`__node_{id}`)
    /// is untouched: wrapper identity must survive a release
    /// (see `release_object`).
    pub fn object_id_for_node(&mut self, node: &NodeRef) -> Result<JsObjectId, JsError> {
        let obj = crate::bindings::wrap_node(node, &mut self.context, &self.state);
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
            BoaValue::from(obj),
            &mut self.context,
        );
        Ok(id)
    }

    /// The enumerable string keys of `obj`, as decided by the JS
    /// engine itself (`Object.keys`, M31). `Object.keys` does NOT
    /// invoke getters and needs no descriptor query — Boa 0.22
    /// exposes none publicly (`__get_own_property__` is
    /// `pub(crate)`). The call goes through the realm's
    /// INTRINSIC `Object` constructor (not `globalThis.Object`,
    /// which page code could shadow) and is a plain native
    /// function call, not an `eval`. A throw (e.g. a Proxy
    /// `ownKeys` trap) fails the whole call — never a silent
    /// fallback to "everything enumerable", which would be a lie.
    pub(crate) fn enumerable_keys(
        &mut self,
        obj: &JsObject,
    ) -> Result<std::collections::HashSet<String>, JsError> {
        let object_ctor = self
            .context
            .intrinsics()
            .constructors()
            .object()
            .constructor();
        let keys_fn = object_ctor
            .get(JsString::from("keys"), &mut self.context)
            .map_err(|e| boa_error_to_js(&e, None))?;
        let Some(keys_obj) = keys_fn.as_object() else {
            return Err(JsError::new("Object.keys is not available"));
        };
        if !keys_obj.is_callable() {
            return Err(JsError::new("Object.keys is not available"));
        }
        let result = keys_obj
            .call(
                &BoaValue::undefined(),
                &[BoaValue::from(obj.clone())],
                &mut self.context,
            )
            .map_err(|e| boa_error_to_js(&e, None))?;
        let Some(array_obj) = result.as_object() else {
            return Err(JsError::new("Object.keys did not return an array"));
        };
        let array = JsArray::from_object(array_obj.clone())
            .map_err(|_| JsError::new("Object.keys did not return an array"))?;
        let len = array
            .length(&mut self.context)
            .map_err(|e| boa_error_to_js(&e, None))?;
        let mut out: std::collections::HashSet<String> = std::collections::HashSet::new();
        for i in 0..len {
            let item = array_obj
                .get(i as u32, &mut self.context)
                .map_err(|e| boa_error_to_js(&e, None))?;
            if let Some(s) = item.as_string() {
                out.insert(s.to_std_string_lossy());
            }
        }
        Ok(out)
    }

    /// Own properties of a live object (CDP
    /// `Runtime.getProperties`, M27). With `own_only` false the
    /// prototype chain is walked too (via `__proto__`, capped at
    /// 32 links; own properties win on name clashes). Symbol keys
    /// are skipped (no CDP representation); a throwing getter
    /// fails the whole call. Every object value is stored in
    /// `__veyra_refs` by `boa_to_host`, exactly like an evaluate
    /// result, so its `objectId` resolves afterwards.
    /// Enumerability is decided per link by `enumerable_keys`
    /// (M31): a key from `own_property_keys` that `Object.keys`
    /// does not list is `enumerable: false` — that is how an
    /// array's `length` and a `defineProperty` non-enumerable
    /// property are honestly reported.
    pub fn object_properties(
        &mut self,
        id: JsObjectId,
        own_only: bool,
    ) -> Result<Vec<ObjectProperty>, JsError> {
        let value = self.resolve_object(id)?;
        let Some(mut obj) = value.as_object() else {
            return Err(JsError::new(format!("object {id} is not an object")));
        };
        let mut out: Vec<ObjectProperty> = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        for _link in 0..32 {
            let keys = obj
                .own_property_keys(&mut self.context)
                .map_err(|e| boa_error_to_js(&e, None))?;
            let enumerable = self.enumerable_keys(&obj)?;
            for key in keys {
                let name = match &key {
                    PropertyKey::String(s) => s.to_std_string_lossy(),
                    // Canonical numeric keys ("0", "1") arrive as
                    // Index keys; CDP names them by their decimal.
                    PropertyKey::Index(i) => i.get().to_string(),
                    // Symbol keys: skipped, like `JSON.stringify`.
                    PropertyKey::Symbol(_) => continue,
                };
                if !seen.insert(name.clone()) {
                    continue;
                }
                let item = obj
                    .get(key, &mut self.context)
                    .map_err(|e| boa_error_to_js(&e, None))?;
                let is_enumerable = enumerable.contains(&name);
                out.push(ObjectProperty {
                    name,
                    is_node: Self::value_is_node(&item),
                    value: self.boa_to_host(item),
                    enumerable: is_enumerable,
                });
            }
            if own_only {
                break;
            }
            let proto = obj
                .get(
                    PropertyKey::String(JsString::from("__proto__")),
                    &mut self.context,
                )
                .map_err(|e| boa_error_to_js(&e, None))?;
            match proto.as_object() {
                Some(p) => obj = p,
                None => break,
            }
        }
        Ok(out)
    }

    /// Drop a live-object handle (`Runtime.releaseObject`, M27):
    /// the `__obj_{id}` ref entry is removed, so the id no longer
    /// resolves. The DOM wrapper cache (`__node_{id}`) is
    /// untouched — wrapper identity must survive a release.
    /// Releasing an unknown id is a no-op success.
    pub fn release_object(&mut self, id: JsObjectId) {
        crate::bindings::delete_from_refs(
            &self.state,
            &format!("__obj_{id}"),
            &mut self.context,
        );
    }

    /// Whether a Boa value is a DOM node wrapper (its native data
    /// is a `NodeData`).
    pub(crate) fn value_is_node(value: &BoaValue) -> bool {
        value
            .as_object()
            .map(|o| o.downcast_ref::<crate::bindings::NodeData>().is_some())
            .unwrap_or(false)
    }

    /// Parse + load + link + evaluate `source` as a module whose
    /// absolute URL is `url` (M10). The URL is the module's path:
    /// `import.meta.url` reads it back, and relative imports
    /// resolve against it. The module is always parsed fresh —
    /// use this for inline entries (two inline modules share the
    /// document URL but are different modules) and for
    /// `js-eval --module`. Returns the number of distinct modules
    /// newly loaded by this call (the entry itself + its imports,
    /// deduped by URL) when the evaluation promise fulfills after
    /// draining jobs; a parse error, link error or rejection
    /// becomes a `JsError` whose message is the JS-level rejection
    /// string (never a Rust backtrace). On failure the count is
    /// dropped: dependencies that did load stay cached, but are
    /// not counted until an entry that uses them succeeds.
    /// Also returns the rejection reason (M128) — the thrown
    /// value for `window.onerror`'s 5th argument; `None` on
    /// success or when there is no thrown value.
    pub fn eval_module(
        &mut self,
        source: &str,
        url: &str,
    ) -> (Result<usize, JsError>, Option<JsValue>) {
        self.eval_module_with_mode(source, url, None)
    }

    /// Like `eval_module`, but records the entry's credentials
    /// mode (M144 item 5) keyed by the parsed module's IDENTITY,
    /// right after parsing and before evaluation — so the entry's
    /// imports inherit it (§2.2) and two inline modules sharing
    /// the document URL never collide (URL-keying made the last
    /// recording win). `None` records nothing (the default
    /// `same-origin` applies on lookup) — for non-entry uses.
    pub fn eval_module_with_mode(
        &mut self,
        source: &str,
        url: &str,
        mode: Option<crate::CredentialsMode>,
    ) -> (Result<usize, JsError>, Option<JsValue>) {
        let module = match Module::parse(
            Source::from_bytes(source).with_path(std::path::Path::new(url)),
            None,
            &mut self.context,
        ) {
            Ok(module) => module,
            Err(e) => return (Err(boa_error_to_js(&e, Some(url))), None),
        };
        if let Some(mode) = mode {
            self.module_loader.record_mode(&module, mode);
        }
        // Register the entry under its URL BEFORE loading, so a
        // self-import (or an import of the entry from a dependency)
        // resolves to this same module identity instead of a second
        // parse of the same URL — otherwise the module would
        // evaluate twice and TDZ checks on its own bindings would
        // see already-initialized values (Test262
        // `eval-self-once`, `instn-named-bndng-*`). Inline entries
        // are exempt: they share the document URL but are distinct
        // modules, so they must never be cache-deduped.
        if self.document_url().as_deref() != Some(url) {
            self.module_loader.insert(url, module.clone());
        }
        let before = self.module_loader.module_count();
        let (result, thrown) = self.run_module(module, url);
        match result {
            Ok(()) => (Ok(self.module_loader.module_count() - before + 1), thrown),
            Err(err) => (Err(err), thrown),
        }
    }

    /// Like `eval_module`, but for external entries: when a module
    /// for `url` was already parsed (as an import, or as an
    /// earlier `<script type="module" src>` with the same URL),
    /// the cached module is reused — Boa returns its
    /// already-fulfilled evaluation promise, so it does not
    /// re-run, and the count for the entry itself is 0. Otherwise
    /// the source is parsed and cached under `url` for later
    /// entries/imports. Returns the distinct modules newly loaded
    /// (entry included when freshly parsed). Also returns the
    /// rejection reason (M128) — see `eval_module`.
    pub fn eval_module_cached(
        &mut self,
        source: &str,
        url: &str,
    ) -> (Result<usize, JsError>, Option<JsValue>) {
        self.eval_module_cached_with_mode(source, url, None)
    }

    /// Like `eval_module_cached`, but records the entry's
    /// credentials mode (M144 item 5) keyed by the parsed
    /// module's identity when the module is freshly parsed. A
    /// cache hit does NOT re-record: the module's fetch options
    /// are its first fetch's (a duplicate entry with a different
    /// `crossorigin` does not re-fetch). `None` records nothing.
    pub fn eval_module_cached_with_mode(
        &mut self,
        source: &str,
        url: &str,
        mode: Option<crate::CredentialsMode>,
    ) -> (Result<usize, JsError>, Option<JsValue>) {
        let before = self.module_loader.module_count();
        let module = match self.module_loader.cached(url) {
            Some(module) => module,
            None => {
                let module = match Module::parse(
                    Source::from_bytes(source).with_path(std::path::Path::new(url)),
                    None,
                    &mut self.context,
                ) {
                    Ok(module) => module,
                    Err(e) => return (Err(boa_error_to_js(&e, Some(url))), None),
                };
                if let Some(mode) = mode {
                    self.module_loader.record_mode(&module, mode);
                }
                self.module_loader.insert(url, module.clone());
                module
            }
        };
        let (result, thrown) = self.run_module(module, url);
        match result {
            Ok(()) => (Ok(self.module_loader.module_count() - before), thrown),
            Err(err) => (Err(err), thrown),
        }
    }

    /// Evaluate a module as a module (like `eval_module`) and
    /// return its namespace's exported bindings as
    /// `(name, value)` pairs, in namespace order. For
    /// `veyra js-eval --module`. An empty namespace yields an
    /// empty vec (a side-effect-only module still runs).
    pub fn eval_module_exports(
        &mut self,
        source: &str,
        url: &str,
    ) -> Result<Vec<(String, JsValue)>, JsError> {
        let module = Module::parse(
            Source::from_bytes(source).with_path(std::path::Path::new(url)),
            None,
            &mut self.context,
        )
        .map_err(|e| boa_error_to_js(&e, Some(url)))?;
        // Same self-import identity rule as `eval_module`: the
        // entry must be in the loader cache under its URL before
        // loading, unless it is an inline entry (URL == document
        // URL), which must never be cache-deduped.
        if self.document_url().as_deref() != Some(url) {
            self.module_loader.insert(url, module.clone());
        }
        self.run_module(module.clone(), url).0?;
        let namespace = module.namespace(&mut self.context);
        let keys = namespace
            .own_property_keys(&mut self.context)
            .map_err(|e| boa_error_to_js(&e, Some(url)))?;
        let mut out = Vec::new();
        for key in keys {
            let name = key.to_string();
            // The namespace exotic object carries Symbol.toStringTag
            // ("Module") — that is not an export; skip symbol keys.
            if name.starts_with("Symbol(") {
                continue;
            }
            let value = namespace
                .get(key, &mut self.context)
                .map_err(|e| boa_error_to_js(&e, Some(url)))?;
            out.push((name, self.boa_to_host(value)));
        }
        self.drain_staging();
        Ok(out)
    }

    /// Parse a module, load its imports and link it — WITHOUT
    /// evaluating it. For Test262 `$DONOTEVALUATE` tests and for
    /// negative tests whose expected failure phase is `parse` or
    /// `resolution`: those must fail (or succeed, for a
    /// `$DONOTEVALUATE` test) before any module body runs. The
    /// load promise is drained and must fulfill before `link()` is
    /// called (Boa requires that order).
    pub fn parse_link_module(&mut self, source: &str, url: &str) -> Result<(), JsError> {
        let module = Module::parse(
            Source::from_bytes(source).with_path(std::path::Path::new(url)),
            None,
            &mut self.context,
        )
        .map_err(|e| boa_error_to_js(&e, Some(url)))?;
        let promise = module.load(&mut self.context);
        let _ = self.drain_jobs();
        match promise.state() {
            PromiseState::Fulfilled(_) => {}
            PromiseState::Rejected(reason) => {
                let message = match reason.to_string(&mut self.context) {
                    Ok(s) => s.to_std_string_lossy(),
                    Err(_) => format!("{reason:?}"),
                };
                // M139: the reason's `.stack` (see
                // `reason_position`) — same extraction as the
                // other two rejection sites.
                let (line, column) = self.reason_position(&reason);
                self.drain_staging();
                let mut err = JsError::new(message).with_filename(url);
                err.line = line;
                err.column = column;
                return Err(err);
            }
            PromiseState::Pending => {
                self.drain_staging();
                return Err(JsError::new(
                    "module load did not settle after draining jobs",
                )
                .with_filename(url));
            }
        }
        module
            .link(&mut self.context)
            .map_err(|e| boa_error_to_js(&e, Some(url)))?;
        self.drain_staging();
        Ok(())
    }

    /// Best-effort (line, column) from a promise-rejection
    /// reason (M139): an Error object's `.stack` carries the
    /// throw site (first frame, frame-first — see
    /// `parse_boa_error_position`); a primitive reason has no
    /// `.stack` → (None, None), honestly (0,0). Shared by ALL
    /// THREE rejection sites (`settle_if_done`,
    /// `parse_link_module`, `run_module`) — before M139 only
    /// `run_module` extracted it, so a dynamic `import()` of a
    /// module throwing `new Error` reported (0,0) even though
    /// the position was right there in the reason's stack
    /// (audit probe `m131-audit-probe2.log`). `JsValue` has no
    /// property access in Boa 0.22 — go through the object
    /// when the reason is one.
    pub(crate) fn reason_position(&mut self, reason: &BoaValue) -> (Option<u32>, Option<u32>) {
        match reason.as_object() {
            Some(obj) => match obj.get(JsString::from("stack"), &mut self.context) {
                Ok(stack) => match stack.as_string() {
                    Some(s) => parse_boa_error_position(&s.to_std_string_lossy()),
                    None => (None, None),
                },
                Err(_) => (None, None),
            },
            None => (None, None),
        }
    }

    /// Shared tail of the module entry points: load + link +
    /// evaluate, drain jobs, then read the promise state. A
    /// promise still pending after the drain is an error — the
    /// engine is synchronous, so a module that never settles must
    /// not silently pass.
    /// Evaluate a module's promise to settlement. Returns the
    /// outcome AND the rejection reason (M128): the reason is the
    /// thrown value for `window.onerror`'s 5th argument.
    /// `reason.to_string()` carries no position, so the position
    /// is parsed from the reason's `.stack` property (Boa Error
    /// objects expose it; a primitive reason has none → `(0, 0)`)
    /// and stored on the returned `JsError`.
    pub(crate) fn run_module(
        &mut self,
        module: Module,
        url: &str,
    ) -> (Result<(), JsError>, Option<JsValue>) {
        let promise = module.load_link_evaluate(&mut self.context);
        let _ = self.drain_jobs();
        match promise.state() {
            PromiseState::Fulfilled(_) => {
                self.drain_staging();
                (Ok(()), None)
            }
            PromiseState::Rejected(reason) => {
                let message = match reason.to_string(&mut self.context) {
                    Ok(s) => s.to_std_string_lossy(),
                    Err(_) => format!("{reason:?}"),
                };
                // M139: the reason's `.stack` (see
                // `reason_position`) — an Error reason carries
                // the throw site, a primitive reason honestly
                // reports (0,0).
                let (line, column) = self.reason_position(&reason);
                self.drain_staging();
                let mut err = JsError::new(message).with_filename(url);
                err.line = line;
                err.column = column;
                (Err(err), Some(self.boa_to_host(reason.clone())))
            }
            PromiseState::Pending => {
                self.drain_staging();
                (
                    Err(JsError::new(
                        "module evaluation did not settle after draining jobs",
                    )
                    .with_filename(url)),
                    None,
                )
            }
        }
    }
}
