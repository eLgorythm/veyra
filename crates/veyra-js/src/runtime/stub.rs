use super::*;

#[cfg(not(feature = "js"))]
impl BoaRuntime {
    /// Stub constructor: builds the (empty) host state only. No
    /// `Context` exists in this build, so no bindings are installed
    /// and no script can ever run.
    pub fn new(document: &Document) -> Result<Self, JsError> {
        let shared = Rc::new(RefCell::new(SharedDocState {
            document_root: document.root.clone(),
            document_url: document.url.clone(),
            ..SharedDocState::default()
        }));
        let state = Rc::new(RefCell::new(HostState::new(shared)));
        Ok(BoaRuntime {
            state,
            timezone: veyra_core::timezone::new_timezone_cell(),
            console_logs: Vec::new(),
            script_errors: Vec::new(),
        })
    }

    /// Stub constructor with an empty document (for `js-eval`).
    pub fn new_empty() -> Result<Self, JsError> {
        Self::new(&Document::new())
    }

    /// Stub sandbox constructor (M111): a fresh per-realm
    /// `HostState` over the same shared document. No `Context`
    /// exists in this build, so it can never run scripts.
    pub fn new_sandbox(shared: &Rc<RefCell<SharedDocState>>) -> Result<Self, JsError> {
        let state = Rc::new(RefCell::new(HostState::new(shared.clone())));
        Ok(BoaRuntime {
            state,
            timezone: veyra_core::timezone::new_timezone_cell(),
            console_logs: Vec::new(),
            script_errors: Vec::new(),
        })
    }

    /// Stub worker constructor (M120): same shape as the stub
    /// `new_sandbox` — a fresh per-realm `HostState` over the
    /// same shared document. No `Context` exists in this build,
    /// so it can never run scripts.
    pub fn new_worker(shared: &Rc<RefCell<SharedDocState>>) -> Result<Self, JsError> {
        let state = Rc::new(RefCell::new(HostState::new(shared.clone())));
        Ok(BoaRuntime {
            state,
            timezone: veyra_core::timezone::new_timezone_cell(),
            console_logs: Vec::new(),
            script_errors: Vec::new(),
        })
    }

    /// Always errors: JavaScript is disabled in this build.
    pub fn eval(&mut self, _source: &str, filename: &str) -> Result<JsValue, JsError> {
        Err(JsError::new(
            "JavaScript is disabled in this build (feature `js` off)",
        )
        .with_filename(filename))
    }

    /// M128 stub: no JS runs in this build, so there is never a
    /// thrown value — kept only so the executor compiles without
    /// the `js` feature.
    pub fn eval_with_thrown(
        &mut self,
        source: &str,
        filename: &str,
    ) -> (Result<JsValue, JsError>, Option<JsValue>) {
        (self.eval(source, filename), None)
    }

    /// M128 stub: no JS runs in this build, so there is nothing
    /// to report — kept only so the executor compiles without the
    /// `js` feature.
    pub fn report_window_error(&mut self, _err: &JsError, _thrown: Option<JsValue>) {}

    /// M108 stub: never callable in this build (no `eval` can
    /// have produced a value), so this is unreachable in
    /// practice — kept only so the executor compiles without
    /// the `js` feature.
    pub fn call_value_if_callable(
        &mut self,
        _value: JsValue,
        _filename: &str,
    ) -> Result<(), JsError> {
        Ok(())
    }

    /// Always errors: JavaScript is disabled in this build.
    pub fn eval_module(
        &mut self,
        _source: &str,
        url: &str,
    ) -> (Result<usize, JsError>, Option<JsValue>) {
        (
            Err(JsError::new(
                "JavaScript is disabled in this build (feature `js` off)",
            )
            .with_filename(url)),
            None,
        )
    }

    /// Always errors: JavaScript is disabled in this build.
    /// (M144 item 5 stub: the executor's `with_mode` call site
    /// compiles without the `js` feature.)
    pub fn eval_module_with_mode(
        &mut self,
        _source: &str,
        url: &str,
        _mode: Option<crate::CredentialsMode>,
    ) -> (Result<usize, JsError>, Option<JsValue>) {
        (
            Err(JsError::new(
                "JavaScript is disabled in this build (feature `js` off)",
            )
            .with_filename(url)),
            None,
        )
    }

    /// Always errors: JavaScript is disabled in this build.
    pub fn eval_module_cached(
        &mut self,
        _source: &str,
        url: &str,
    ) -> (Result<usize, JsError>, Option<JsValue>) {
        (
            Err(JsError::new(
                "JavaScript is disabled in this build (feature `js` off)",
            )
            .with_filename(url)),
            None,
        )
    }

    /// Always errors: JavaScript is disabled in this build.
    /// (M144 item 5 stub: the executor's `with_mode` call site
    /// compiles without the `js` feature.)
    pub fn eval_module_cached_with_mode(
        &mut self,
        _source: &str,
        url: &str,
        _mode: Option<crate::CredentialsMode>,
    ) -> (Result<usize, JsError>, Option<JsValue>) {
        (
            Err(JsError::new(
                "JavaScript is disabled in this build (feature `js` off)",
            )
            .with_filename(url)),
            None,
        )
    }

    /// Always errors: JavaScript is disabled in this build.
    pub fn parse_link_module(&mut self, _source: &str, url: &str) -> Result<(), JsError> {
        Err(JsError::new(
            "JavaScript is disabled in this build (feature `js` off)",
        )
        .with_filename(url))
    }

    /// Always errors: JavaScript is disabled in this build.
    pub fn eval_module_exports(
        &mut self,
        _source: &str,
        url: &str,
    ) -> Result<Vec<(String, JsValue)>, JsError> {
        Err(JsError::new(
            "JavaScript is disabled in this build (feature `js` off)",
        )
        .with_filename(url))
    }

    /// No jobs exist without a runtime.
    pub fn drain_jobs(&mut self) -> usize {
        0
    }

    /// No timers exist without a runtime.
    pub fn tick(&mut self, _now: Instant) -> usize {
        0
    }

    /// No clock exists without a runtime (M114 stub).
    pub fn refresh_now(&mut self) {}

    /// Rust-only dispatch: no JS listeners can exist in this build.
    pub fn dispatch_event(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        bubbles: bool,
        cancelable: bool,
    ) -> bool {
        let mut event = veyra_dom::Event::new(event_type);
        event.bubbles = bubbles;
        event.cancelable = cancelable;
        veyra_dom::dispatch_event(target, event)
    }

    /// Dispatch a `click` event (bubbles, cancelable) at `target`.
    pub fn dispatch_click(&mut self, target: &NodeRef) -> bool {
        self.dispatch_event(target, "click", true, true)
    }

    /// Stub (M229): no JS listeners in any realm.
    pub fn dispatch_event_isolated(
        &mut self,
        _target: &NodeRef,
        _event_type: &str,
        _bubbles: bool,
        _cancelable: bool,
    ) -> bool {
        true
    }

    /// Stub (M195): no JS, no file selection — honest error,
    /// same message as the real path's validation. Kept so
    /// the engine compiles without the `js` feature.
    pub fn set_input_files(
        &mut self,
        _target: &NodeRef,
        _files: Vec<SelectedFile>,
    ) -> Result<(), String> {
        Err("node is not a file input element".to_string())
    }

    /// Stub (M126): no-op — focus state is only observable
    /// through JS (`document.activeElement`, `focus` events),
    /// and no JS can run in this build. Kept so the engine
    /// compiles without the `js` feature.
    pub fn focus_node(&mut self, _target: &NodeRef) {}

    /// Stub (M153): no active element can exist without JS —
    /// the real accessor lives in the `js` impl block next to
    /// `focus_node`. Kept so the AX builder compiles without
    /// the `js` feature (the `focused` property is then
    /// always false, as the plan §5 already allowed).
    pub fn active_element_node(&self) -> Option<NodeRef> {
        None
    }

    /// Rust-only dispatch (M37): no JS listeners can exist in
    /// this build, so the mouse coordinates / button / detail
    /// have no observer — the plain Rust event still runs, like
    /// `dispatch_event` above.
    pub fn dispatch_mouse_event(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        init: MouseEventInit,
    ) -> bool {
        let _ = init;
        self.dispatch_event(target, event_type, true, true)
    }

    /// Rust-only dispatch (M40): no JS listeners can exist in
    /// this build, so the touch lists have no observer — the
    /// plain Rust event still runs, like `dispatch_event` above.
    pub fn dispatch_touch_event(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        init: TouchEventInit,
    ) -> bool {
        let _ = init;
        self.dispatch_event(target, event_type, true, true)
    }

    /// Stub (M57): no JS listeners exist in this build, and
    /// `popstate` targets the window (no node to dispatch at),
    /// so there is nothing to run.
    pub fn dispatch_popstate(&mut self, _state_value: Option<&IdbValue>) -> bool {
        false
    }

    /// Stub (M102): same shape as `dispatch_popstate` — no JS
    /// listeners exist in this build, so there is nothing to
    /// run.
    pub fn dispatch_hashchange(&mut self, _old_url: &str, _new_url: &str) -> bool {
        false
    }

/// Stub (M181): same shape as `dispatch_popstate`.
    pub fn dispatch_page_transition(&mut self, _kind: &str, _persisted: bool) -> bool {
        false
    }

    /// Stub (M110): same shape as `dispatch_hashchange` — no JS
    /// listeners exist in this build, so there is nothing to
    /// run.
    pub fn dispatch_dom_content_loaded(&mut self) -> bool {
        false
    }

    /// Stub (M110): same shape as `dispatch_hashchange`.
    pub fn dispatch_load(&mut self) -> bool {
        false
    }

    /// Stub (M119): same shape as `dispatch_load`.
    pub fn dispatch_load_in_sandbox(&mut self) -> bool {
        false
    }

    /// Stub (M110): same shape as `dispatch_hashchange`.
    pub fn dispatch_readystatechange(&mut self) -> bool {
        false
    }

    /// Stub (M38): no JS listeners exist in this build, so there
    /// is no editable target and no text to insert.
    pub fn insert_text(&mut self, _text: &str) -> bool {
        false
    }

    /// Stub (M38): no JS listeners exist in this build.
    pub fn dispatch_key_event(
        &mut self,
        _kind: KeyEventKind,
        _key: &str,
        _code: &str,
        _text: &str,
        _vk_code: i32,
        _location: i32,
        _modifiers: u32,
    ) {
    }

    /// No objects exist without a runtime.
    pub fn is_node_object(&mut self, _id: JsObjectId) -> bool {
        false
    }

    /// No objects exist without a runtime.
    pub fn object_exists(&mut self, _id: JsObjectId) -> bool {
        false
    }

    /// Always errors: JavaScript is disabled in this build.
    pub fn node_for_object_id(&mut self, _id: JsObjectId) -> Result<NodeRef, JsError> {
        Err(JsError::new(
            "JavaScript is disabled in this build (feature `js` off)",
        ))
    }

    /// Always errors: JavaScript is disabled in this build.
    pub fn object_id_for_node(&mut self, _node: &NodeRef) -> Result<JsObjectId, JsError> {
        Err(JsError::new(
            "JavaScript is disabled in this build (feature `js` off)",
        ))
    }

    /// Always errors: JavaScript is disabled in this build.
    pub fn object_properties(
        &mut self,
        _id: JsObjectId,
        _own_only: bool,
    ) -> Result<Vec<ObjectProperty>, JsError> {
        Err(JsError::new(
            "JavaScript is disabled in this build (feature `js` off)",
        ))
    }

    /// No refs exist without a runtime.
    pub fn release_object(&mut self, _id: JsObjectId) {}
}

impl JsRuntime for BoaRuntime {
    fn eval(&mut self, source: &str, filename: &str) -> Result<JsValue, JsError> {
        BoaRuntime::eval(self, source, filename)
    }

    // Gated like `serialize_object` below: in the stub build there
    // is no inherent `eval_awaited` / `call_function_on`, so an
    // unconditional delegation here would resolve to this very
    // trait method and recurse forever (stack overflow). Without
    // the override the trait defaults apply instead: `eval_awaited`
    // falls back to plain `eval`, `call_function_on` returns the
    // disabled error.
    #[cfg(feature = "js")]
    fn eval_awaited(
        &mut self,
        source: &str,
        filename: &str,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        BoaRuntime::eval_awaited(self, source, filename, wait)
    }

    #[cfg(feature = "js")]
    fn call_function_on(
        &mut self,
        function_source: &str,
        this_object: Option<JsObjectId>,
        args: &[CallArgument],
        await_promise: bool,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        BoaRuntime::call_function_on(self, function_source, this_object, args, await_promise, wait)
    }

    // Gated: in the stub build there is no inherent
    // `serialize_object`, so the trait default (`None`) applies
    // there. (An unconditional delegation like the one above for
    // `call_function_on` would resolve to this very trait method
    // in the stub build and recurse forever.)
    #[cfg(feature = "js")]
    fn serialize_object(
        &mut self,
        id: JsObjectId,
        max_depth: u32,
    ) -> Option<SerializedValue> {
        BoaRuntime::serialize_object(self, id, max_depth)
    }

    fn drain_jobs(&mut self) -> usize {
        BoaRuntime::drain_jobs(self)
    }

    fn console_logs(&self) -> &[ConsoleEntry] {
        BoaRuntime::console_logs(self)
    }

    fn clear_console(&mut self) {
        BoaRuntime::clear_console(self)
    }
}


#[cfg(all(test, not(feature = "js")))]
mod stub_tests {
    use super::*;

    #[test]
    pub(crate) fn stub_is_inert() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        assert!(!rt.js_enabled());
        assert!(rt.eval("1 + 1", "t").is_err());
        assert_eq!(rt.drain_jobs(), 0);
        assert_eq!(rt.tick(Instant::now()), 0);
        assert!(rt.console_logs().is_empty());
        assert!(rt.script_errors().is_empty());
        assert!(!rt.take_mutated());
    }
}
