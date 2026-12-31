use super::*;


/// Concrete Boa implementation. Bindings are implemented against
/// `BoaRuntime` directly (see the honesty note in `lib.rs`); the
/// `JsRuntime` trait covers the engine seam, not every binding call.
pub struct BoaRuntime {
    #[cfg(feature = "js")]
    pub(crate) context: Context,
    /// The URL-based module loader installed on the `Context`
    /// (M10). Kept so entry modules can reuse its parse cache and
    /// so the executor can diff its module count. `None` in the
    /// no-`js` stub build.
    #[cfg(feature = "js")]
    pub(crate) module_loader: std::rc::Rc<crate::loader::VeyraModuleLoader>,
    pub(crate) state: Rc<RefCell<HostState>>,
    /// Timezone override cell for `Emulation.setTimezoneOverride`
    /// (M147). Boa-free (`Rc<RefCell<..>>` over a parsed zone),
    /// so it exists in the stub build too; the `HostHooks`
    /// that read it are installed only in the `js` build.
    pub(crate) timezone: veyra_core::timezone::TimezoneOverride,
    /// Owned console log (drained from staging; see module docs).
    pub(crate) console_logs: Vec<ConsoleEntry>,
    /// Owned script errors (drained from staging; see module docs).
    pub(crate) script_errors: Vec<JsError>,
}

/// Parse Boa's throw position out of a `JsError` message (M128).
/// Returns 1-based `(line, column)`. Shapes, all observed live
/// from Boa 0.22.0 (`veyra js-eval`, 2026-11-23). Precedence
/// matters — the first line's trailing position is the OUTERMOST
/// frame (where the error escaped), NOT the throw site:
/// `function f(){ throw new Error('deep'); } f();` reports
/// `Error: deep (js-eval:5:2)` on the first line (the `f()` call)
/// but `at f (js-eval:2:9)` on the first frame (the throw).
/// Chrome's `window.onerror` reports the throw site, so:
/// 1. the FIRST stack frame's `(FILE:LINE:COL)` —
///    `    at f (js-eval:2:9)` / `    at <main> (js-eval:1:7)`
///    (a string throw has no position on its first line, only
///    here); split from the right on `:` so a URL filename with
///    a port survives;
/// 2. else the first line's trailing `(FILE:LINE:COL)` — only
///    when there is no stack at all;
/// 3. else `at line L, col C` — a SyntaxError reports
///    `... at line 1, col 7 (native)`.
/// Returns `(None, None)` when no shape matches — the caller
/// then reports `(0, 0)`, never a fabricated position.
/// (M131: the protocol layers now read `line`/`column` from the
/// `JsError` fields populated here — M96's `parse_boa_position`
/// in the protocol crates, which searched for `" at:"` and
/// matched NONE of these shapes, was deleted in M131; see the
/// M131 eval doc §2.1.)
#[cfg(feature = "js")]
pub(crate) fn parse_boa_error_position(message: &str) -> (Option<u32>, Option<u32>) {
    // Shared tail parser: `(FILE:LINE:COL)` → (line, col).
    pub(crate) fn paren_position(s: &str) -> Option<(u32, u32)> {
        let open = s.rfind('(')?;
        let close = s[open + 1..].find(')')?;
        let inside = &s[open + 1..open + 1 + close];
        let (before_col, col) = inside.rsplit_once(':')?;
        let col: u32 = col.parse().ok()?;
        let (_file, line) = before_col.rsplit_once(':')?;
        let line: u32 = line.parse().ok()?;
        Some((line, col))
    }
    // (1) First stack frame — the throw site.
    for line in message.lines() {
        if line.trim_start().starts_with("at ") {
            if let Some(pos) = paren_position(line) {
                return (Some(pos.0), Some(pos.1));
            }
        }
    }
    // (2) First line's trailing position — no stack at all.
    let first_line = message.lines().next().unwrap_or("");
    if let Some(pos) = paren_position(first_line) {
        return (Some(pos.0), Some(pos.1));
    }
    // (3) SyntaxError shape: `... at line 1, col 7 (native)`.
    if let Some(at) = message.find("at line ") {
        let rest = &message[at + 8..];
        if let Some((line_s, col_rest)) = rest.split_once(", col ") {
            let col_digits: String = col_rest
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let (Ok(line), Ok(col)) =
                (line_s.trim().parse::<u32>(), col_digits.parse::<u32>())
            {
                return (Some(line), Some(col));
            }
        }
    }
    (None, None)
}

/// Convert a Boa error into the host `JsError` (M7). The throw
/// position is parsed out of the message string (Boa 0.22
/// surfaces it nowhere else) and stored 1-based on the error —
/// see `parse_boa_error_position`.
#[cfg(feature = "js")]
pub(crate) fn boa_error_to_js(err: &BoaError, filename: Option<&str>) -> JsError {
    let message = err.to_string();
    let (line, column) = parse_boa_error_position(&message);
    let mut js_err = JsError::new(message);
    js_err.line = line;
    js_err.column = column;
    if let Some(name) = filename {
        js_err.filename = Some(name.to_string());
    }
    js_err
}

impl BoaRuntime {
    /// Move the staging buffers into the owned vecs. Called at the
    /// end of every public entry point that can run JS.
    /// `pub(crate)`: the merged walk (M121, `events.rs`) drains
    /// the PEER runtime's staging at the end of a sandbox walk —
    /// a main listener's `console.log` / throw during the merge
    /// must surface in the same command, exactly as the drain
    /// replay's own `drain_staging` did before it.
    #[cfg_attr(not(feature = "js"), allow(dead_code))]
    pub(crate) fn drain_staging(&mut self) {
        let mut state = self.state.borrow_mut();
        self.console_logs.append(&mut state.console_staging);
        self.script_errors.append(&mut state.errors_staging);
        // M203 A200-H8: retain only the newest entries. The
        // staging push site already caps a single burst, so
        // this bounds accumulation across entry points.
        if self.console_logs.len() > MAX_CONSOLE_ENTRIES {
            let excess = self.console_logs.len() - MAX_CONSOLE_ENTRIES;
            self.console_logs.drain(..excess);
        }
        if self.script_errors.len() > MAX_CONSOLE_ENTRIES {
            let excess = self.script_errors.len() - MAX_CONSOLE_ENTRIES;
            self.script_errors.drain(..excess);
        }
    }

    pub fn console_logs(&self) -> &[ConsoleEntry] {
        &self.console_logs
    }

    pub fn script_errors(&self) -> &[JsError] {
        &self.script_errors
    }

    pub fn clear_console(&mut self) {
        self.console_logs.clear();
        self.state.borrow_mut().console_staging.clear();
    }

    /// Restore console entries into a fresh runtime (M161):
    /// `Engine::setup_js_for` preserves the old runtime's log
    /// across a rebuild, so console output recorded during a
    /// navigation-triggering command is not lost with the old
    /// realm. The actor's watermark diff (`console_new`) stays
    /// exact: preserved entries keep their positions, so the
    /// tail after `before` holds exactly the entries recorded
    /// during the command — including a `console.debug` tag
    /// Playwright's `setContent` waits on.
    /// M209 A200-M10: record an engine-side error (e.g. a
    /// drained navigation that failed) in the console log
    /// instead of swallowing it.
    pub fn push_console_entry(&mut self, level: ConsoleLevel, message: String) {
        self.console_logs.push(ConsoleEntry { level, message });
        if self.console_logs.len() > MAX_CONSOLE_ENTRIES {
            let excess = self.console_logs.len() - MAX_CONSOLE_ENTRIES;
            self.console_logs.drain(..excess);
        }
    }

    pub fn restore_console_logs(&mut self, mut logs: Vec<ConsoleEntry>) {
        // M203 A200-H8: same retention cap as drain_staging.
        if logs.len() > MAX_CONSOLE_ENTRIES {
            let excess = logs.len() - MAX_CONSOLE_ENTRIES;
            logs.drain(..excess);
        }
        self.console_logs = logs;
    }

    /// Record a host-side script error (executor cap skips, eval
    /// failures surfaced by the executor). Called outside JS
    /// execution, so it writes to the owned vec directly.
    pub(crate) fn record_script_error(&mut self, err: JsError) {
        self.script_errors.push(err);
    }

    /// True when this runtime can actually run JavaScript (the `js`
    /// feature is on). The stub always returns false.
    #[cfg(feature = "js")]
    pub fn js_enabled(&self) -> bool {
        true
    }

    /// True when this runtime can actually run JavaScript (the `js`
    /// feature is on). The stub always returns false.
    #[cfg(not(feature = "js"))]
    pub fn js_enabled(&self) -> bool {
        false
    }

    pub fn set_max_script_bytes(&mut self, bytes: usize) {
        self.state.borrow_mut().max_script_bytes = bytes;
    }

    /// The tab's shared document state (M111) — the handle a
    /// sandbox runtime is built from (`new_sandbox`). Feature-
    /// independent: exists in the stub build too.
    pub fn shared_doc(&self) -> Rc<RefCell<SharedDocState>> {
        self.state.borrow().shared.clone()
    }

    /// Set the viewport `window.innerWidth` / `window.innerHeight`
    /// report (M12 Fase B). Called by `Engine` on resize and when
    /// a fresh runtime is created; the getters read this cell, so
    /// no runtime rebuild is needed.
    pub fn set_viewport(&mut self, width: f32, height: f32) {
        let old = self.state.borrow().shared.borrow().viewport.get();
        self.state.borrow().shared.borrow().viewport.set((width, height));
        // M232: MediaQueryList change events on a real resize.
        #[cfg(feature = "js")]
        if old != (width, height) {
            crate::media_query_bindings::notify_media_change(&mut self.context, &self.state);
            self.drain_staging();
        }
    }

    /// M232: forward emulated media preferences for
    /// `matchMedia`; fires `change` on flipped lists.
    pub fn set_media_preferences(
        &mut self,
        scheme: veyra_css::ColorScheme,
        motion: veyra_css::ReducedMotion,
    ) {
        let changed = {
            let state = self.state.borrow();
            let shared = state.shared.borrow();
            let changed = shared.color_scheme.get() != scheme
                || shared.reduced_motion.get() != motion;
            shared.color_scheme.set(scheme);
            shared.reduced_motion.set(motion);
            changed
        };
        #[cfg(feature = "js")]
        if changed {
            crate::media_query_bindings::notify_media_change(&mut self.context, &self.state);
            self.drain_staging();
        }
    }

    /// Set the emulated touch-point count `navigator.maxTouchPoints`
    /// reports (M40). Called by `Engine` when touch emulation is
    /// toggled and when a fresh runtime is created; the getter
    /// reads the cell, so no runtime rebuild is needed.
    /// M215: set the device pixel ratio (emulation-aware).
    pub fn set_device_pixel_ratio(&mut self, dpr: f32) {
        let dpr = if dpr > 0.0 { dpr } else { 1.0 };
        self.state.borrow().shared.borrow().device_pixel_ratio.set(dpr);
    }

    pub fn set_max_touch_points(&mut self, points: u32) {
        self.state.borrow().shared.borrow().max_touch_points.set(points);
    }

    /// M218: set offline emulation; on change dispatch
    /// `offline`/`online` at the window (trusted, no bubble).
    pub fn set_offline(&mut self, offline: bool) {
        let _changed = {
            let state = self.state.borrow();
            let shared = state.shared.borrow();
            let old = shared.offline.get();
            shared.offline.set(offline);
            old != offline
        };
        #[cfg(feature = "js")]
        if _changed && offline {
            // M250: going offline disconnects live
            // WebSockets in this realm (spec network
            // conditions: error + close 1006), before the
            // `offline` event so handlers see final states.
            crate::ws_bindings::disconnect_all_ws(&mut self.context, &self.state);
            // M254: offline aborts live EventSource streams
            // and holds reconnect until online.
            crate::eventsource_bindings::set_sse_offline(&self.state, true);
        }
        #[cfg(feature = "js")]
        if _changed && !offline {
            crate::eventsource_bindings::set_sse_offline(&self.state, false);
        }
        #[cfg(feature = "js")]
        if _changed {
            use crate::bindings::{wrap_event, EventState};
            let kind = if offline { "offline" } else { "online" };
            let event_state = Rc::new(RefCell::new(EventState::new(kind.to_string(), false, false, false)));
            event_state.borrow_mut().is_trusted = true;
            let event_obj = wrap_event(event_state.clone(), &mut self.context, &self.state);
            crate::events::dispatch_event_at_window(&mut self.context, &self.state, &event_state, &event_obj);
            self.drain_staging();
        }
    }
    pub fn is_offline(&self) -> bool {
        self.state.borrow().shared.borrow().offline.get()
    }

    /// M249: BiDi emulation overrides resolved by the engine
    /// store. Cells live in shared doc state, so every realm
    /// of the tab (window/sandbox/frame/worker) reads them.
    pub fn set_user_agent_override(&mut self, ua: Option<&str>) {
        *self.state.borrow().shared.borrow_mut().user_agent_override.borrow_mut() =
            ua.map(|s| s.to_string());
    }

    pub fn set_locale_override(&mut self, locale: Option<&str>) {
        *self.state.borrow().shared.borrow_mut().locale_override.borrow_mut() =
            locale.map(|s| s.to_string());
    }

    pub fn set_geolocation_override(&mut self, geo: Option<GeolocationOverride>) {
        *self.state.borrow().shared.borrow_mut().geolocation_override.borrow_mut() = geo;
    }

    pub fn set_screen_area_override(&mut self, area: Option<(u32, u32)>) {
        self.state.borrow().shared.borrow().screen_area_override.set(area);
    }

    /// M249: orientation override; on an effective type
    /// change fire `change` at screen.orientation and the
    /// legacy `orientationchange` at window (trusted).
    pub fn set_orientation_override(&mut self, orientation: Option<&str>) {
        let changed = {
            let state = self.state.borrow();
            let shared = state.shared.borrow();
            let old = shared.orientation_override.borrow().clone();
            *shared.orientation_override.borrow_mut() =
                orientation.map(|s| s.to_string());
            old.as_deref() != orientation
        };
        #[cfg(feature = "js")]
        if changed {
            crate::navigator_window_bindings::notify_orientation_change(
                &mut self.context,
                &self.state,
            );
            self.drain_staging();
        }
    }

    /// Install the per-browser-context clipboard store (M147):
    /// the shared `Rc` the `navigator.clipboard` binding reads
    /// and writes. Called by `Engine` when a fresh runtime is
    /// created; the store itself lives in the engine's
    /// `clipboard_stores` map, so the text survives runtime
    /// rebuilds (navigation) and is shared by every tab of
    /// the context — but never by another context.
    pub fn set_clipboard_store(&mut self, store: Rc<RefCell<ClipboardStore>>) {
        self.state.borrow().shared.borrow_mut().clipboard = Some(store);
    }

    /// Set the `Emulation.setTimezoneOverride` zone (M147):
    /// the IANA zone NAME (`None` clears, back to system local
    /// time). Called by `Engine` when the override changes and
    /// when a fresh runtime is created; the `HostHooks` read
    /// the cell, so no runtime rebuild is needed.
    pub fn set_timezone_override(&mut self, name: Option<&str>) {
        veyra_core::timezone::set_timezone_cell(&self.timezone, name);
    }

    /// Set the navigation-history length `window.history.length`
    /// reports (M52). Called by `Engine` when a fresh runtime
    /// is created for a document; the getter reads the cell, so
    /// no runtime rebuild is needed. (M160: the length also
    /// changes synchronously inside `pushState` / `replaceState`
    /// now — the binding folds the action into this cell, and
    /// the drain overwrites it with the engine's final value.)
    pub fn set_history_length(&mut self, length: usize) {
        self.state.borrow().shared.borrow().history_length.set(length);
    }

    /// Set the navigation-history index `history_index` holds
    /// (M160): the current entry's index into the tab's
    /// history. Called by `Engine` wherever it maintains
    /// `history_length` (setup, navigation, the pushState /
    /// replaceState / traverse drain arms); the binding's
    /// synchronous fold reads it to compute the post-push
    /// length.
    pub fn set_history_index(&mut self, index: usize) {
        self.state.borrow().shared.borrow().history_index.set(index);
    }

    /// Set the current entry's history state `window.history.state`
    /// (M57). `None` = no state (reads as `null`).
    pub fn set_history_state(&mut self, state: Option<IdbValue>) {
        self.state.borrow().shared.borrow_mut().history_state = state;
    }

    /// Set the document URL `location.href` reads (M57): a
    /// `pushState` / `replaceState` changes the document's URL
    /// without rebuilding the runtime, so the drain updates it
    /// in place (same cell the `location` getter reads).
    pub fn set_document_url(&mut self, url: String) {
        self.state.borrow().shared.borrow_mut().document_url = Some(url);
    }

    /// M201 H2/H3: install document policy + sandbox flags.
    /// M202: when CSP forbids eval, the realm's `eval` /
    /// `Function` (and async/generator constructors) are
    /// replaced with throwing stubs BEFORE any page script
    /// runs. When eval is allowed the intrinsics are left
    /// untouched, so direct-eval scope semantics are exact.
    /// Automation evaluate runs through `Context::eval`
    /// directly and is never blocked (it is not page eval).
    pub fn set_document_policy(
        &mut self,
        policy: veyra_core::DocumentPolicy,
        sandbox: Option<veyra_core::SandboxFlags>,
    ) {
        let eval_allowed = policy.allows_eval();
        let shared = self.state.borrow().shared.clone();
        {
            let mut shared = shared.borrow_mut();
            shared.policy = policy;
            shared.sandbox = sandbox;
        }
        #[cfg(feature = "js")]
        if eval_allowed {
            let installed = shared.borrow().csp_eval_stub_installed;
            if installed {
                shared.borrow_mut().csp_eval_stub_installed = false;
                let restore = r#"
(() => {
  const o = globalThis.__veyra_eval_originals;
  delete globalThis.__veyra_eval_originals;
  if (!o) return;
  Object.defineProperty(globalThis, "eval", {
    value: o.eval, writable: true, configurable: true });
  Object.defineProperty(globalThis, "Function", {
    value: o.Function, writable: true, configurable: true });
  try { Object.defineProperty(o.Function.prototype, "constructor", {
    value: o.Function, writable: true, configurable: true }); } catch (e) {}
  try { Object.defineProperty(
    Object.getPrototypeOf(async function () {}), "constructor",
    { value: o.asyncFn, writable: true, configurable: true }); } catch (e) {}
  try { Object.defineProperty(
    Object.getPrototypeOf(function* () {}), "constructor",
    { value: o.genFn, writable: true, configurable: true }); } catch (e) {}
  try { Object.defineProperty(
    Object.getPrototypeOf(async function* () {}), "constructor",
    { value: o.asyncGenFn, writable: true, configurable: true }); } catch (e) {}
})();
"#;
                let _ = self
                    .context
                    .eval(boa_engine::Source::from_bytes(restore));
            }
        }
        #[cfg(feature = "js")]
        if !eval_allowed && !shared.borrow().csp_eval_stub_installed {
            shared.borrow_mut().csp_eval_stub_installed = true;
            // Temporary report hook: the patch captures it in
            // a closure and deletes the global, so page code
            // cannot reach it.
            {
                let report = crate::bindings::native_fn(
                    &mut self.context,
                    "__veyra_csp_violation",
                    0,
                    &self.state,
                    |_this, _args, state, _ctx| {
                        state
                            .borrow()
                            .shared
                            .borrow_mut()
                            .csp_reports
                            .push(("script-src".to_string(), "eval".to_string()));
                        Ok(BoaValue::undefined())
                    },
                );
                let gate = crate::bindings::native_fn(
                    &mut self.context,
                    "__veyra_csp_eval_gate",
                    0,
                    &self.state,
                    |_this, _args, state, _ctx| {
                        Ok(BoaValue::from(
                            state.borrow().shared.borrow().privileged_eval_depth > 0,
                        ))
                    },
                );
                let global = self.context.global_object();
                let _ = global.set(
                    boa_engine::js_string!("__veyra_csp_eval_gate"),
                    BoaValue::from(gate),
                    false,
                    &mut self.context,
                );
                let _ = global.set(
                    boa_engine::js_string!("__veyra_csp_violation"),
                    BoaValue::from(report),
                    false,
                    &mut self.context,
                );
            }
            // Replace every reachable code-generation entry
            // point. The originals become unreachable from
            // page code: global `eval`/`Function`,
            // `Function.prototype.constructor` (covers
            // `(() => {}).constructor`), and the async /
            // generator function constructors.
            let patch = r#"
(() => {
  const report = globalThis.__veyra_csp_violation;
  delete globalThis.__veyra_csp_violation;
  const gate = globalThis.__veyra_csp_eval_gate;
  delete globalThis.__veyra_csp_eval_gate;
  const refuse = () => {
    try { report(); } catch (e) {}
    throw new EvalError(
      "Refused to evaluate a string as JavaScript because " +
      "'unsafe-eval' is not an allowed source of script in " +
      "the following Content Security Policy directive");
  };
  const OrigFunction = Function;
  const OrigEval = eval;
  const blocked = function (...args) {
    if (gate()) return OrigFunction(...args);
    refuse();
  };
  const blockedEval = function (...args) {
    if (gate()) return OrigEval(...args);
    refuse();
  };
  Object.defineProperty(globalThis, "eval", {
    value: blockedEval, writable: true, configurable: true,
  });
  Object.defineProperty(globalThis, "Function", {
    value: blocked, writable: true, configurable: true,
  });
  try {
    Object.defineProperty(OrigFunction.prototype, "constructor", {
      value: blocked, writable: true, configurable: true,
    });
  } catch (e) {}
  Object.defineProperty(globalThis, "__veyra_eval_originals", {
    value: {
      eval: OrigEval,
      Function: OrigFunction,
      asyncFn: Object.getPrototypeOf(async function () {}).constructor,
      genFn: Object.getPrototypeOf(function* () {}).constructor,
      asyncGenFn: Object.getPrototypeOf(async function* () {}).constructor,
    },
    configurable: true,
  });
  const wrapCtor = (orig) => function (...args) {
    if (gate()) return orig(...args);
    refuse();
  };
  try {
    const o = Object.getPrototypeOf(async function () {}).constructor;
    Object.defineProperty(
      Object.getPrototypeOf(async function () {}), "constructor",
      { value: wrapCtor(o), writable: true, configurable: true });
  } catch (e) {}
  try {
    const o = Object.getPrototypeOf(function* () {}).constructor;
    Object.defineProperty(
      Object.getPrototypeOf(function* () {}), "constructor",
      { value: wrapCtor(o), writable: true, configurable: true });
  } catch (e) {}
  try {
    const o = Object.getPrototypeOf(async function* () {}).constructor;
    Object.defineProperty(
      Object.getPrototypeOf(async function* () {}), "constructor",
      { value: wrapCtor(o), writable: true, configurable: true });
  } catch (e) {}
})();
"#;
            let _ = self
                .context
                .eval(boa_engine::Source::from_bytes(patch));
        }
    }

    /// M202: `document.referrer` for this document.
    pub fn set_document_referrer(&mut self, referrer: String) {
        self.state.borrow().shared.borrow_mut().document_referrer = referrer;
    }

    /// M202: install the HSTS lookup hook.
    pub fn set_hsts_hook(&mut self, hook: HstsHook) {
        self.state.borrow().shared.borrow_mut().hsts_hook = Some(hook);
    }

    /// M202: take queued CSP violation reports.
    /// M202: raise/lower automation-evaluate privilege for
    /// the CSP eval gate (see SharedDocState field).
    pub fn set_privileged_eval(&mut self, on: bool) {
        let state = self.state.borrow();
        let mut shared = state.shared.borrow_mut();
        if on {
            shared.privileged_eval_depth += 1;
        } else {
            shared.privileged_eval_depth =
                shared.privileged_eval_depth.saturating_sub(1);
        }
    }

    pub fn take_csp_reports(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.state.borrow().shared.borrow_mut().csp_reports)
    }

    /// Set `document.readyState` (M80): the engine drives
    /// the transitions (`Loading` is the fresh-runtime
    /// default; `Interactive` at DOMContentLoaded;
    /// `Complete` at load finish). The state cell exists in
    /// both the `js` and the stub build (shared `HostState`).
    pub fn set_ready_state(&mut self, state: ReadyState) {
        self.state.borrow().shared.borrow_mut().ready_state = state;
    }

    /// Read `document.readyState` (M80), for tests and the
    /// engine. The JS binding reads the same cell.
    pub fn ready_state(&self) -> ReadyState {
        self.state.borrow().shared.borrow().ready_state
    }

    /// M192: engine syncs `document.visibilityState`.
    pub fn set_visibility_hidden(&mut self, hidden: bool) {
        self.state.borrow().shared.borrow_mut().visibility_hidden = hidden;
    }

    /// Take the deferred history actions recorded since the last
    /// drain (M57). `Engine::after_js_for` applies them in call
    /// order. Works in the stub build too (empty vec: no JS ran).
    /// M211: resolve a `blob:` URL minted by this document
    /// (dynamic img/script/link loading in the engine).
    pub fn lookup_blob(&self, url: &str) -> Option<(Vec<u8>, String)> {
        #[cfg(feature = "js")]
        {
            crate::blob_bindings::lookup_blob_url(&self.state, url)
                .map(|(bytes, mime)| ((*bytes).clone(), mime))
        }
        #[cfg(not(feature = "js"))]
        {
            let _ = url;
            None
        }
    }

    pub fn take_history_actions(&mut self) -> Vec<HistoryAction> {
        self.state.borrow().shared.borrow().history_actions.take()
    }

    /// Take the queued `document.write` rewrite recorded since
    /// the last drain (M161). `Engine::after_js_for` applies it
    /// LAST, after every other deferred action. `None` when
    /// nothing was queued (or when a previous drain in the same
    /// evaluate already took it — the once-per-evaluate guard).
    pub fn take_write_rewrite(&mut self) -> Option<(String, String)> {
        self.state
            .borrow()
            .shared
            .borrow()
            .write_state
            .borrow_mut()
            .take_rewrite()
    }

    /// Take the deferred form submissions recorded since the
    /// last drain (M66). `Engine::after_js_for` navigates them
    /// in call order, right after the history actions. Works in
    /// the stub build too (empty vec: no JS ran).
    pub fn take_submit_actions(&mut self) -> Vec<SubmitAction> {
        self.state.borrow().shared.borrow().submit_actions.take()
    }

    /// Take the deferred anchor navigations recorded since
    /// the last drain (M67). `Engine::after_js_for`
    /// navigates them in call order, right after the form
    /// submissions. Works in the stub build too (empty vec:
    /// no JS ran).
    pub fn take_navigate_actions(&mut self) -> Vec<NavigateAction> {
        self.state.borrow().shared.borrow().navigate_actions.take()
    }

    /// M214: drain queued file-chooser input nodes.
    pub fn take_file_chooser_requests(&mut self) -> Vec<NodeRef> {
        self.state
            .borrow()
            .shared
            .borrow()
            .file_chooser_requests
            .take()
    }

    /// Take the deferred page reloads recorded since the
    /// last drain (M174). `Engine::after_js_for` reloads
    /// them in call order, right after the navigations.
    /// Works in the stub build too (empty vec: no JS ran).
    pub fn take_reload_actions(&mut self) -> Vec<ReloadAction> {
        self.state.borrow().shared.borrow().reload_actions.take()
    }

    /// The engine-assigned worker id of this runtime (M120):
    /// `Some(id)` only for worker runtimes, `None` otherwise.
    /// Works in the stub build too (always `None`: no worker
    /// can exist without JS).
    pub fn worker_id(&self) -> Option<u64> {
        self.state.borrow().worker_id.get()
    }

    /// Set the worker id (M120): called by the engine right
    /// after `new_worker`, before the script runs.
    pub fn set_worker_id(&mut self, id: u64) {
        self.state.borrow_mut().worker_id.set(Some(id));
    }

    /// Install the tab's frame registry + this runtime's own
    /// frame id (M179): called by the engine right after
    /// creation for the main, sandbox, and frame runtimes.
    /// `frame_id: None` = top-level window.
    pub fn set_frame_registry(
        &mut self,
        registry: Rc<RefCell<FrameRegistry>>,
        frame_id: Option<u64>,
    ) {
        let shared = self.state.borrow().shared.clone();
        let mut shared = shared.borrow_mut();
        shared.input_state = registry.borrow().input_state.clone();
        shared.frames = Some(registry);
        shared.frame_id = frame_id;
    }

    /// Install the engine-wide cross-tab window registry +
    /// this tab's identity in it (M217): called by the engine
    /// for the main, sandbox, and frame runtimes, like
    /// `set_frame_registry`.
    pub fn set_window_registry(
        &mut self,
        registry: Rc<RefCell<crate::window_registry::WindowRegistry>>,
        tab_id: u64,
        window_id: u64,
        browser_context_id: String,
    ) {
        let shared = self.state.borrow().shared.clone();
        let mut shared = shared.borrow_mut();
        shared.windows = Some(registry);
        shared.tab_id = Some(tab_id);
        shared.window_id = Some(window_id);
        shared.browser_context_id = Some(browser_context_id);
    }

    /// Drain deferred frame navigations (M179). Works in the
    /// stub build too (empty vec: no JS ran).
    pub fn take_frame_navigations(&self) -> Vec<(u64, String)> {
        self.state
            .borrow()
            .shared
            .borrow()
            .frame_navigations
            .take()
    }

    /// Drain the tab's deferred worker lifecycle actions
    /// (M120): `new Worker()` / `terminate()` / `close()`
    /// queued by any realm of the tab since the last drain.
    /// Takes from the SHARED state, so draining from any
    /// runtime of the tab is equivalent. Works in the stub
    /// build too (empty vec: no JS ran).
    pub fn take_worker_actions(&self) -> Vec<WorkerAction> {
        self.state.borrow().shared.borrow().worker_actions.take()
    }

    /// Drain the tab's worker→page `postMessage` payloads
    /// (M120): (worker id, JSON string) pairs queued by worker
    /// runtimes since the last drain. The engine dispatches
    /// each at the page's `Worker` object. Works in the stub
    /// build too (empty vec: no JS ran).
    pub fn take_worker_outbound(&self) -> Vec<(u64, crate::indexed_db::IdbValue)> {
        self.state.borrow().shared.borrow().worker_outbound.take()
    }

    /// Install the host hook for `fetch()` (M8). `Engine` calls
    /// this after creating the runtime; the hook is backed by the
    /// engine's HTTP client. Without a hook, `fetch()` rejects.
    pub fn set_fetch_hook(&mut self, hook: FetchHook) {
        self.state.borrow().shared.borrow_mut().fetch_hook = Some(hook);
    }

    /// Install the user-prompt hook (M245, BiDi dialog).
    pub fn set_prompt_hook(&mut self, hook: PromptHook) {
        self.state.borrow().shared.borrow_mut().prompt_hook = Some(hook);
    }

    /// M245: install the BiDi preload-script channel send
    /// function as `globalThis.__veyra_bidi_channel` for one
    /// preload run. The dispatch-wrapped preload source
    /// captures and deletes the global before page scripts
    /// run; the closure keeps working when the preload stores
    /// the send function. `callback` receives the channel
    /// name and the data as a BiDi RemoteValue JSON shape.
    pub fn install_bidi_channel(
        &mut self,
        channel: String,
        callback: Rc<dyn Fn(String, serde_json::Value)>,
    ) {
        #[cfg(not(feature = "js"))]
        {
            let _ = (channel, callback);
        }
        #[cfg(feature = "js")]
        {
        let func = crate::bindings::native_fn(
            &mut self.context,
            "__veyra_bidi_channel",
            1,
            &self.state,
            move |_this, args, _state, ctx| {
                let data = args
                    .first()
                    .map(|v| remote_value_json(v, ctx, 0))
                    .unwrap_or_else(|| serde_json::json!({"type": "undefined"}));
                callback(channel.clone(), data);
                Ok(BoaValue::undefined())
            },
        );
        let global = self.context.global_object();
        let _ = global.set(
            boa_engine::js_string!("__veyra_bidi_channel"),
            BoaValue::from(func),
            false,
            &mut self.context,
        );
        }
    }

    /// Install the WebSocket cookie hook (M220 A200-M7).
    pub fn set_ws_cookie_hook(&mut self, hook: WsCookieHook) {
        self.state.borrow().shared.borrow_mut().ws_cookie_hook = Some(hook);
    }

    /// Install the `document.cookie` hook (M233).
    pub fn set_document_cookie_hook(&mut self, hook: DocumentCookieHook) {
        self.state.borrow().shared.borrow_mut().document_cookie_hook = Some(hook);
    }

    /// Install the async host hook for `fetch()` / XHR (M208
    /// A200-H11). `Engine` calls this alongside
    /// `set_fetch_hook`; a request the hook declines (`None`)
    /// still runs on the synchronous hook.
    pub fn set_async_fetch_hook(&mut self, hook: AsyncFetchHook) {
        self.state.borrow().shared.borrow_mut().async_fetch_hook = Some(hook);
    }

    /// Install the host hook for `HTMLImageElement.complete` /
    /// `naturalWidth` / `naturalHeight` (M54). `Engine` calls
    /// this after creating the runtime; the hook is backed by
    /// the tab's per-load image-state map (populated by
    /// `load_images`). Without a hook, every `src`d image reads
    /// as never-attempted instead of a guessed `complete`.
    pub fn set_image_hook(&mut self, hook: ImageHook) {
        self.state.borrow().shared.borrow_mut().image_hook = Some(hook);
    }

    /// M240: install the decoded-pixel hook for canvas
    /// `drawImage` / `createPattern` with an `<img>` source.
    pub fn set_image_pixels_hook(&mut self, hook: ImagePixelsHook) {
        self.state.borrow().shared.borrow_mut().image_pixels_hook = Some(hook);
    }

    /// Install the host hook for `Element.getBoundingClientRect()`
    /// (M35). `Engine` calls this after creating the runtime; the
    /// hook is backed by the engine's geometry map (refreshed on
    /// every layout rebuild). Without a hook, the method throws
    /// a `TypeError` instead of returning fake zeros.
    pub fn set_layout_hook(&mut self, hook: LayoutHook) {
        self.state.borrow().shared.borrow_mut().layout_hook = Some(hook);
    }

    /// Install the host hook for scrolling (M88). `Engine` calls
    /// this after creating the runtime; the hook is backed by
    /// the tab's `ScrollMaps` (the closure captures clones of
    /// the maps' `Rc`s, never `HostState` itself). Without a
    /// hook, every scroll member throws a `TypeError` instead
    /// of pretending to scroll.
    pub fn set_scroll_hook(&mut self, hook: ScrollHook) {
        self.state.borrow().shared.borrow_mut().scroll_hook = Some(hook);
    }

    /// Clone the tab's scroll maps out (M88): the Engine uses
    /// this at setup (to build the `ScrollHook` and the
    /// scroll-aware layout/hit-test closures) and at layout
    /// refresh (to populate the maps from the layout tree).
    /// Cloning the `Rc`s is cheap; the maps themselves stay
    /// shared with the runtime.
    pub fn scroll_maps(&self) -> crate::scroll::ScrollMaps {
        self.state.borrow().shared.borrow().scroll_maps.clone()
    }

    /// M232: the shared DOM-mutation generation cell (see
    /// `SharedDocState::mutation_generation`); the engine's
    /// layout/style hook closures capture the clone.
    pub fn mutation_generation(&self) -> Rc<Cell<u64>> {
        self.state.borrow().shared.borrow().mutation_generation.clone()
    }

    /// M260: the shared style-only generation cell (see
    /// `SharedDocState::style_generation`).
    pub fn style_generation(&self) -> Rc<Cell<u64>> {
        self.state.borrow().shared.borrow().style_generation.clone()
    }

    /// Install the host hook for `window.getComputedStyle()` /
    /// `Element.checkVisibility()` (M37). `Engine` calls this
    /// after creating the runtime; the hook is backed by the
    /// engine's flat style snapshot (refreshed whenever the style
    /// map is rebuilt). Without a hook, both methods throw a
    /// `TypeError` instead of returning guessed values.
    pub fn set_style_hook(&mut self, hook: StyleHook) {
        self.state.borrow().shared.borrow_mut().style_hook = Some(hook);
    }

    /// Install the host hook for `window.localStorage` /
    /// `window.sessionStorage` (M49). `Engine` calls this after
    /// creating the runtime; the hook is backed by the engine's
    /// `StorageMaps` (local keyed by browser context + origin,
    /// session by tab + origin). Without a hook, both globals
    /// throw a `TypeError` instead of returning a fake store.
    pub fn set_storage_hook(&mut self, hook: crate::storage::StorageHook) {
        self.state.borrow().shared.borrow_mut().storage_hook = Some(hook);
    }

    /// Install the host hook for `window.indexedDB` (M51).
    /// `Engine` calls this after creating the runtime; the hook
    /// is backed by the engine's `IdbMaps` (per browser context
    /// + origin). Without a hook, the `indexedDB` accessor
    /// throws a `TypeError` instead of returning a fake factory.
    pub fn set_idb_hook(&mut self, hook: crate::indexed_db::IdbHook) {
        self.state.borrow().shared.borrow_mut().idb_hook = Some(hook);
    }

    /// M261: install the Cache Storage hook.
    pub fn set_cache_hook(&mut self, hook: crate::cache_storage::CacheHook) {
        self.state.borrow().shared.borrow_mut().cache_hook = Some(hook);
    }

    /// M270: install the service-worker store + identity.
    pub fn set_sw_store(
        &mut self,
        store: Rc<RefCell<crate::sw_store::SwStore>>,
        context: &str,
        client_id: &str,
    ) {
        let shared = self.state.borrow().shared.clone();
        let mut s = shared.borrow_mut();
        s.sw_store = Some(store);
        s.sw_context = context.to_string();
        s.sw_client_id = client_id.to_string();
    }

    /// M270: deliver queued SW page events/messages here.
    pub fn dispatch_sw_page_events(&mut self) {
        #[cfg(feature = "js")]
        {
            crate::service_worker::drain_page_events(&mut self.context, &self.state);
            self.drain_staging();
        }
    }

    /// Install the host hook for `document.elementFromPoint()` /
    /// `document.elementsFromPoint()` (M37). `Engine` calls this
    /// after creating the runtime; the hook is backed by the
    /// engine's geometry map over the current document root.
    /// Without a hook, both methods throw a `TypeError` instead
    /// of returning a guessed element.
    pub fn set_hit_test_hook(&mut self, hook: HitTestHook) {
        self.state.borrow().shared.borrow_mut().hit_test_hook = Some(hook);
    }

    /// Install the host hook for module imports (M10). `Engine`
    /// calls this after creating the runtime; the hook is backed
    /// by the engine's resource loader (same MIME gate and caps
    /// as classic scripts). Without a hook, every import fails
    /// with a recorded error. The hook is read by the module
    /// loader at load time, so it may be installed after the
    /// runtime is created.
    pub fn set_module_fetch_hook(&mut self, hook: crate::loader::ModuleFetchHook) {
        self.state.borrow().shared.borrow_mut().module_fetch_hook = Some(hook);
    }

    /// Install (or clear, with `None`) the document's import map
    /// (M136). Called by the engine from `run_scripts`, after
    /// collecting the document's `<script type="importmap">`
    /// elements and before any module entry runs. The loader
    /// reads the map at load time, so it may be installed after
    /// the runtime is created; `import.meta.resolve` closures
    /// capture a clone of the map at module-evaluation time.
    pub fn set_import_map(&mut self, map: Option<crate::import_map::ImportMap>) {
        self.state.borrow().shared.borrow_mut().import_map = map;
    }

    /// Release everything this runtime holds for its document.
    /// Call BEFORE the runtime is dropped, when its tab navigates
    /// away or closes — the runtime MUST NOT be used afterwards.
    ///
    /// Why a reset is needed, not just a drop (M47 Phase 2):
    /// Boa 0.22's GC heap is THREAD-LOCAL (`boa_gc::BOA_GC`) and
    /// shared by every `Context` on the thread; dropping a
    /// `Context` does NOT free its objects. The ~175 native
    /// functions installed by `install_globals` each capture a
    /// clone of this runtime's `HostState` `Rc`, so the state
    /// survives the drop (measured: 177 strong refs after
    /// `drop(runtime)`, loader fully freed). And the state holds
    /// JS values — listener/observer/timer callbacks, the
    /// `__veyra_refs` root object — which Boa's mark-sweep treats
    /// as ROOTS: they keep the old realm's global object alive,
    /// which keeps the natives alive, which keeps the state alive.
    /// A cross-boundary cycle that `boa_gc::force_collect()` can
    /// NOT break (measured: still 177 refs after a forced
    /// collect, even after a second runtime ran). Resetting the
    /// state to default drops, deterministically and at once: the
    /// style hook (→ the old style snapshot), the layout and
    /// hit-test hooks (→ geometry map + hit root), the fetch and
    /// module hooks (→ the resource loader + network sink), the
    /// listeners/observers/timers/`refs` (→ the old realm's GC
    /// roots), and the document root (→ the old DOM). The emptied
    /// `HostState` shell itself survives until Boa's GC collects
    /// the natives — it is a few hundred bytes of empty maps plus
    /// a fresh empty document root, not the old document.
    pub fn release_document(&mut self) {
        // M111 §2.9: unregister this runtime's mutation-log cursor
        // before the state is replaced, or the dead cursor would
        // pin the shared log forever. The replacement `HostState`
        // gets a fresh `host_id` (it never observes old mutations).
        #[cfg(feature = "js")]
        {
            let host_id = self.state.borrow().host_id;
            self.state
                .borrow()
                .shared
                .borrow_mut()
                .mutation_cursors
                .borrow_mut()
                .remove(&host_id);
        }
        *self.state.borrow_mut() = HostState::default();
        self.console_logs.clear();
        self.script_errors.clear();
    }

    /// Number of distinct modules parsed for this document (entry
    /// + imports, deduped by URL). 0 in the no-`js` stub build.
    pub fn module_count(&self) -> usize {
        #[cfg(feature = "js")]
        {
            self.module_loader.module_count()
        }
        #[cfg(not(feature = "js"))]
        {
            0
        }
    }

    pub fn max_script_bytes(&self) -> usize {
        self.state.borrow().max_script_bytes
    }

    /// True when a binding mutated the DOM since the last call, and
    /// resets the flag. `Engine` polls this after every JS entry
    /// point and calls `Engine::note_dom_mutation()` when it is true.
    pub fn take_mutated(&mut self) -> bool {
        let borrowed = self.state.borrow();
        let mut shared = borrowed.shared.borrow_mut();
        let mutated = shared.mutated;
        shared.mutated = false;
        mutated
    }


    /// Snapshot every dirty canvas surface into a shareable
    /// bitmap map (M85): DOM-node pointer → `DecodedImage`, for
    /// the display builder (`PaintEngine::set_canvas_bitmaps`).
    /// Returns `None` when nothing drew since the last call
    /// (the engine then skips the paint-dirty mark entirely).
    /// Surfaces whose element is no longer in the document are
    /// dropped from the registry (a removed `<canvas>` must not
    /// keep painting, and must not pin its bitmap).
    #[cfg(feature = "js")]
    pub fn take_canvas_bitmaps(
        &mut self,
    ) -> Option<HashMap<usize, std::rc::Rc<veyra_resource::DecodedImage>>> {
        let borrowed = self.state.borrow();
        let mut shared = borrowed.shared.borrow_mut();
        if !shared.canvas_bitmaps_dirty || shared.canvas_surfaces.is_empty() {
            shared.canvas_bitmaps_dirty = false;
            return None;
        }
        shared.canvas_bitmaps_dirty = false;
        Some(Self::snapshot_canvas_bitmaps_locked(&mut shared))
    }

    /// Snapshot ALL live canvas surfaces, dirty or not (M85):
    /// the tab-change path (`Engine::paint` re-syncs the paint
    /// map when the active tab changes, and a tab drawn BEFORE
    /// it became active is not dirty anymore — its bitmaps
    /// must still come back). Does NOT touch the dirty flag.
    #[cfg(feature = "js")]
    pub fn canvas_bitmaps_snapshot(
        &mut self,
    ) -> HashMap<usize, std::rc::Rc<veyra_resource::DecodedImage>> {
        let borrowed = self.state.borrow();
        let mut shared = borrowed.shared.borrow_mut();
        Self::snapshot_canvas_bitmaps_locked(&mut shared)
    }

    /// The shared snapshot core: live-filter (drop surfaces
    /// whose element left the document) + resize-to-live-attrs
    /// + `to_decoded_image` per surface. The resize is what
    /// makes a `setAttribute('width')` / IDL resize visible
    /// even when no draw ran since (a resize blanks the
    /// bitmap, per spec); an oversize resize keeps the old
    /// size (the documented cap). Caller holds `state`
    /// mutably.
    #[cfg(feature = "js")]
    pub(crate) fn snapshot_canvas_bitmaps_locked(
        state: &mut SharedDocState,
    ) -> HashMap<usize, std::rc::Rc<veyra_resource::DecodedImage>> {
        let live: HashMap<usize, NodeRef> =
            veyra_dom::traversal::descendants_inclusive(&state.document_root)
                .into_iter()
                .map(|n| (std::rc::Rc::as_ptr(&n) as *const () as usize, n))
                .collect();
        let mut out = HashMap::new();
        state.canvas_surfaces.retain(|ptr, surface| {
            let Some(node) = live.get(ptr) else {
                return false;
            };
            let (w, h) = crate::canvas_bindings::canvas_attr_size(node);
            let _ = surface.ensure_size(w, h);
            out.insert(*ptr, surface.to_decoded_image());
            true
        });
        out
    }

    /// The document root this runtime is bound to.
    pub fn document_root(&self) -> NodeRef {
        self.state.borrow().shared.borrow().document_root.clone()
    }

    /// The document URL this runtime is bound to (`None` for
    /// `about:blank` / URL-less documents). The executor uses it
    /// to tell inline module entries (whose URL *is* the document
    /// URL) from external ones (any other URL).
    pub fn document_url(&self) -> Option<String> {
        self.state.borrow().shared.borrow().document_url.clone()
    }
}

/// Outcome of starting an awaited evaluation (M111 §2.9):
/// `Settled` is the completion value (or a non-promise value
/// returned as-is); `Pending` holds the `__veyra_refs` id of a
/// promise that is still pending after the fast drain rounds —
/// the engine polls it with `poll_awaited` while ticking ALL
/// runtimes, so a promise that waits on ANOTHER realm's timer
/// can settle (a promise awaited in a sandbox that resolves
/// when a main-realm `setTimeout` fires — the WaitTask shape —
/// would starve forever under the old blocking await, which
/// only pumped the awaiting runtime's own tick).
pub enum AwaitedStart {
    Settled(JsValue),
    Pending(u64),
}

