//! Method dispatch (BiDi command → result).
//!
//! Fase 1: the §2.3 floor, implemented for real on the
//! `EngineActor` — session, browsingContext (create / navigate /
//! getTree / close / captureScreenshot / reload / activate),
//! script (evaluate / callFunction / addPreloadScript /
//! removePreloadScript / getRealms / createRealm), browser.close, and the
//! `log.entryAdded` event wired from the engine's console log
//! (no polling — the entries come back with the command that
//! produced them, as in M21).
//!
//! Honesty rules (same as M21): unimplemented methods answer
//! `unknown method`; a throwing expression is a `type:
//! "exception"` RESULT, not a transport error; objects carry a
//! REAL resolvable `handle` (the Boa object id), never a
//! fabricated `value`/`preview`; capabilities Veyra does not
//! have (JPEG screenshots, clip
//! regions, primitive `this`) answer `unsupported operation`,
//! never a silent downgrade. Sandboxes (M107) are a named alias
//! onto the tab's single Boa global, not a separate JS context.
//!
//! Dispatch returns `(response, events)`: the JSON reply for the
//! command's `id`, plus events to send right after it (console
//! entries the command produced — gated by subscription).
//! Broadcast events (context created/destroyed, load) do NOT
//! come from here: the connection loop drains them from the
//! actor's broadcast channel AFTER the response, so a `load`
//! event never overtakes its `navigate` response (the M21
//! ordering lesson).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use veyra_devtools::actor::{
    EvaluateOutcome, PauseDecision, PauseMatcher, PauseQuery, PauseSide, TargetEvent,
};
use veyra_devtools::TargetInfo;
use veyra_engine_api::{
    content_type_of, decode_base64, epoch_now, status_text, BidiDisownHandle, BidiLocator,
    BidiNodeError, BidiStartNode, CallArgument, CookieInput, CookieView, InnerTextMatch,
    ColorScheme, EmulationFeature, EmulationValue, GeolocationOverride,
    MediaFeaturesOverride, ReducedMotion, FrameInfo, InterceptDecision, InterceptPhase, JsError, JsObjectId, JsValue, NetworkEvent,
    NetworkKind, InitScriptOwner, FRAME_ID_BASE,
};

use crate::protocol::{error_response, success_response, BidiError, BidiEvent};
use crate::server::ServerState;
use crate::session::Intercept;

/// M105: the real-time bound for BiDi `script.evaluate` /
/// `script.callFunction` with `awaitPromise: true` — the
/// server waits (sleep-sliced tick pumping) up to this long
/// for the promise to settle. 30 s matches Puppeteer's
/// default `waitForSelector` timeout; a node appearing later
/// than the driver's own default timeout is outside what the
/// driver would wait for, and the server must not out-wait
/// the client by much (a lingering command holds the single
/// EngineActor thread). After the bound the error is the
/// same honest "promise did not settle after draining jobs"
/// string. No BiDi cancellation exists for in-flight
/// commands: after a client-side timeout the server command
/// runs to this bound.
const BIDI_AWAIT_WAIT: Duration = Duration::from_secs(30);

/// Dispatch one command. `session` is the connection's live
/// session id (`None` before `session.new`); `session.new` sets
/// it, `session.end` clears it. Always returns a response — an
/// error is a reply, not a transport failure, and the connection
/// stays up.
pub async fn dispatch(
    state: &Arc<ServerState>,
    session: &mut Option<String>,
    id: Value,
    method: &str,
    params: &Value,
) -> (Value, Vec<BidiEvent>) {
    // Every method except `session.new` / `session.status`
    // needs a live session first.
    let has_session = session
        .as_ref()
        .map(|s| state.sessions.contains(s))
        .unwrap_or(false);
    if !matches!(method, "session.new" | "session.status") && !has_session {
        let response = BidiError::invalid_session_id().to_response(id);
        return (response, Vec::new());
    }
    // Snapshot for the scope filter: `session.end` clears
    // `session`, but its flushed held events still belong to
    // the ending session.
    let session_before = session.clone();
    let (result, events): (Result<Value, BidiError>, Vec<BidiEvent>) = match method {
        "session.new" => {
            // M204 A200-M15: one session per connection. A
            // second `session.new` while a session is live is
            // `session not created` and creates NOTHING — the
            // old code minted a new session, overwrote the
            // connection's id, and leaked the first session in
            // the store forever. `session.end` first, then a
            // fresh `session.new` is fine.
            if has_session {
                (
                    Err(BidiError::new(
                        crate::protocol::error_code::SESSION_NOT_CREATED,
                        "this connection already has a live session (session.end first)",
                    )),
                    Vec::new(),
                )
            } else {
                // `session.new` also sets the connection's live
                // session id (the store alone is not enough —
                // the connection must know which session it
                // holds).
                let created = session_new(state, params);
                if let Ok(value) = &created {
                    if let Some(sid) = value["sessionId"].as_str() {
                        *session = Some(sid.to_string());
                    }
                }
                (created, Vec::new())
            }
        }
        "session.status" => (
            Ok(json!({"ready": true, "message": "Veyra BiDi server"})),
            Vec::new(),
        ),
        "session.subscribe" => session_subscribe(state, session, params, true).await,
        "session.unsubscribe" => session_subscribe(state, session, params, false).await,
        "session.end" => session_end(state, session).await,
        // Browser layer (M42): the engine registry is the
        // single source of truth — `"default"` first, then in
        // creation order. `browser.close` shuts the server
        // down (the M22 behaviour).
        "browser.getUserContexts" => {
            (browser_get_user_contexts(state).await, Vec::new())
        }
        // M273 extension: opt-in rendering policy per context.
        "veyra.setRenderingMode" => {
            (veyra_set_rendering_mode(state, params).await, Vec::new())
        }
        // M274 extension: embed facade surface.
        "veyra.getEmbedFacade" => {
            (Ok(json!({"version": veyra_engine_api::embed::Embed::version(),
                "methods": veyra_engine_api::embed::EMBED_METHODS})), Vec::new())
        }
        // M275 extension: performance metrics (incl.
        // incremental-layout reuse accounting) for the
        // active tab, same names as CDP Performance.getMetrics.
        "veyra.getPerformanceMetrics" => {
            match state.actor.performance_metrics_active().await {
                Some(metrics) => {
                    let obj: serde_json::Map<String, Value> = metrics
                        .into_iter()
                        .map(|(k, v)| (k, json!(v)))
                        .collect();
                    (Ok(json!({ "metrics": obj })), Vec::new())
                }
                None => (Err(engine_gone()), Vec::new()),
            }
        }
        "browser.createUserContext" => {
            (browser_create_user_context(state, params).await, Vec::new())
        }
        "browser.removeUserContext" => {
            (browser_remove_user_context(state, params).await, Vec::new())
        }
        // Storage layer (M42): per-context cookies. The
        // `partition` selects the user context (see
        // `storage_partition`).
        "storage.getCookies" => {
            (storage_get_cookies(state, params).await, Vec::new())
        }
        "storage.setCookie" => {
            (storage_set_cookie(state, params).await, Vec::new())
        }
        "storage.deleteCookies" => {
            (storage_delete_cookies(state, params).await, Vec::new())
        }
        "browser.close" => {
            // Graceful shutdown: signal the watch channel; the
            // connection loop sends this response first, then
            // exits on the signal (same as M21 `Browser.close`).
            state.shutdown_tx.send_replace(true);
            (Ok(json!({})), Vec::new())
        }
        "browsingContext.create" => {
            (browsing_context_create(state, session, params).await, Vec::new())
        }
        "browsingContext.navigate" => {
            browsing_context_navigate(state, session, params).await
        }
        "browsingContext.getTree" => {
            (browsing_context_get_tree(state, params).await, Vec::new())
        }
        "browsingContext.close" => {
            (browsing_context_close(state, params).await, Vec::new())
        }
        "browsingContext.captureScreenshot" => {
            (browsing_context_capture_screenshot(state, params).await, Vec::new())
        }
        // M271: print + setBypassCSP (62 -> 64/69 known).
        "browsingContext.print" => {
            (browsing_context_print(state, params).await, Vec::new())
        }
        "browsingContext.setBypassCSP" => {
            (browsing_context_set_bypass_csp(state, params).await, Vec::new())
        }
        "browsingContext.reload" => {
            browsing_context_reload(state, session, params).await
        }
        // M57: JS history traversal over BiDi.
        "browsingContext.traverseHistory" => {
            browsing_context_traverse_history(state, session, params).await
        }
        "browsingContext.activate" => {
            (browsing_context_activate(state, params).await, Vec::new())
        }
        // M215: viewport + devicePixelRatio emulation.
        "browsingContext.setViewport" => {
            (browsing_context_set_viewport(state, params).await, Vec::new())
        }
        // M249/M250: emulation 1a+1b — all 14 commands
        // known (store-backed, partial-labelled, or
        // explicit unsupported).
        "emulation.setGeolocationOverride"
        | "emulation.setMediaFeaturesOverride"
        | "emulation.setNetworkConditions"
        | "emulation.setScriptingEnabled"
        | "emulation.setTimezoneOverride"
        | "emulation.setLocaleOverride"
        | "emulation.setUserAgentOverride"
        | "emulation.setTouchOverride"
        | "emulation.setScreenOrientationOverride"
        | "emulation.setScreenSettingsOverride"
        | "emulation.setScrollbarTypeOverride"
        | "emulation.setTextLayoutModeOverride"
        | "emulation.setForcedColorsModeThemeOverride"
        | "emulation.setViewportMetaOverride" => {
            (emulation_set(state, session, method, params).await, Vec::new())
        }
        // M53: node location + handle release.
        "browsingContext.locateNodes" => {
            (browsing_context_locate_nodes(state, params).await, Vec::new())
        }
        // M59: BiDi network data (response/request bodies).
        "network.getData" => (network_get_data(state, params).await, Vec::new()),
        // M62: BiDi cache control (W3C §7.5.5.12). Synchronous,
        // no pause — the normal dispatch path, like
        // `network.getData`; `is_network_decision` does NOT gain
        // it (it is not a decision — the M60 pump lesson does
        // not apply). There is deliberately NO BiDi
        // `network.setCacheDisabled`: the spec has no such
        // command (it is CDP-only), so it stays `unknown
        // method`.
        "network.setCacheBehavior" => {
            (network_set_cache_behavior(state, session, params).await, Vec::new())
        }
        // M245: remaining non-emulation BiDi surface.
        "browsingContext.handleUserPrompt" => {
            (handle_user_prompt(state, params), Vec::new())
        }
        "network.setExtraHeaders" => {
            (network_set_extra_headers(state, params).await, Vec::new())
        }
        "network.addDataCollector" => {
            (network_add_data_collector(state, params), Vec::new())
        }
        "network.removeDataCollector" => {
            (network_remove_data_collector(state, params), Vec::new())
        }
        "network.disownData" => (network_disown_data(state, params), Vec::new()),
        "permissions.setPermission" => {
            (permissions_set_permission(state, params).await, Vec::new())
        }
        "browser.setDownloadBehavior" => {
            (browser_set_download_behavior(state, params).await, Vec::new())
        }
        // M67: BiDi input actions (W3C §7.9.3.1–2). A normal
        // command, not a network decision — the pump needs no
        // change. M195: `input.setFiles` (§7.9.3.3) joins.
        "input.performActions" => {
            (input_perform_actions(state, session, params).await, Vec::new())
        }
        "input.releaseActions" => {
            (input_release_actions(state, session, params).await, Vec::new())
        }
        "input.setFiles" => {
            (input_set_files(state, session, params).await, Vec::new())
        }
        // M60: BiDi network interception. The five decision
        // commands are answered from the pending table of the
        // session that holds the pause (see
        // `dispatch_network_decision`); add/remove arm the
        // shared engine hook via the actor refcount. M61 adds
        // `network.continueResponse` (response phase only);
        // M64 adds `network.continueWithAuth` (auth phase
        // only).
        "network.addIntercept" => {
            (network_add_intercept(state, session, params).await, Vec::new())
        }
        "network.removeIntercept" => network_remove_intercept(state, session, params),
        "network.continueRequest"
        | "network.continueResponse"
        | "network.continueWithAuth"
        | "network.provideResponse"
        | "network.failRequest" => (
            network_decision_inner(state, session, method, params),
            Vec::new(),
        ),
        "script.disown" => (script_disown(state, params).await, Vec::new()),
        "script.evaluate" => script_evaluate(state, session, params).await,
        "script.callFunction" => script_call_function(state, session, params).await,
        "script.addPreloadScript" => {
            (script_add_preload_script(state, session, params).await, Vec::new())
        }
        "script.removePreloadScript" => {
            (script_remove_preload_script(state, session, params).await, Vec::new())
        }
        "script.getRealms" => (script_get_realms(state, params).await, Vec::new()),
        // M107: `script.createRealm` — window sandboxes are a
        // named alias onto the tab's single Boa global (plan
        // §2.6); there is no `script.createRealm` command in
        // the published WD (2026-02-10 TR) — the WD's sandbox
        // model is get-or-create (§5.1) — so this command is
        // Veyra implementing the planned shape ahead of the WD.
        "script.createRealm" => script_create_realm(state, session, params).await,
        _ => (Err(BidiError::unknown_method(method)), Vec::new()),
    };
    let response = match result {
        Ok(value) => success_response(id, value),
        Err(err) => err.to_response(id),
    };
    // M204 A200-M16: subscription scopes are enforced on
    // every event leaving dispatch, whatever arm produced it.
    (
        response,
        filter_subscribed_events(state, &session_before, events),
    )
}

// ---------------------------------------------------------------------------
// session module
// ---------------------------------------------------------------------------

/// `session.new`: create a tracked session. The returned
/// `sessionId` is REAL (it resolves in the session store).
/// M204 A200-M15: capabilities are NEGOTIATED, not echoed —
/// the returned object lists only what Veyra actually is and
/// honors, a request Veyra cannot satisfy is
/// `session not created` (and creates no session), and
/// vendor-extension capabilities (`goog:*` etc.) are ignored
/// per spec, never echoed back as if honored.
fn session_new(state: &Arc<ServerState>, params: &Value) -> Result<Value, BidiError> {
    let capabilities = negotiate_capabilities(state, params)?;
    let id = state.sessions.create();
    Ok(json!({
        "sessionId": id,
        "capabilities": capabilities,
    }))
}

/// Capability names Veyra recognizes (WebDriver classic set).
/// Anything else without a vendor prefix (`:`) is
/// `invalid argument`, per spec.
const KNOWN_CAPABILITIES: &[&str] = &[
    "browserName",
    "browserVersion",
    "platformName",
    "acceptInsecureCerts",
    "pageLoadStrategy",
    "proxy",
    "setWindowRect",
    "strictFileInteractability",
    "timeouts",
    "unhandledPromptBehavior",
    "webSocketUrl",
];

/// Merge `alwaysMatch` with each `firstMatch` entry and
/// return the honest capability set for the first candidate
/// Veyra can satisfy. No satisfiable candidate →
/// `session not created`. Malformed shapes and unrecognized
/// capability names → `invalid argument`.
fn negotiate_capabilities(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let empty = json!({});
    let requested = params.get("capabilities").unwrap_or(&empty);
    let requested = requested.as_object().ok_or_else(|| {
        BidiError::invalid_argument("params.capabilities must be an object")
    })?;
    let always = match requested.get("alwaysMatch") {
        None => serde_json::Map::new(),
        Some(v) => v
            .as_object()
            .cloned()
            .ok_or_else(|| {
                BidiError::invalid_argument("capabilities.alwaysMatch must be an object")
            })?,
    };
    let firsts: Vec<serde_json::Map<String, Value>> = match requested.get("firstMatch") {
        None => vec![serde_json::Map::new()],
        Some(v) => {
            let list = v.as_array().ok_or_else(|| {
                BidiError::invalid_argument("capabilities.firstMatch must be an array")
            })?;
            if list.is_empty() {
                return Err(BidiError::invalid_argument(
                    "capabilities.firstMatch must not be empty",
                ));
            }
            let mut out = Vec::with_capacity(list.len());
            for entry in list {
                out.push(entry.as_object().cloned().ok_or_else(|| {
                    BidiError::invalid_argument(
                        "capabilities.firstMatch entries must be objects",
                    )
                })?);
            }
            out
        }
    };
    // Validate names/types once over the union: a malformed
    // capability is `invalid argument` even in a firstMatch
    // entry that would not have matched.
    for caps in std::iter::once(&always).chain(firsts.iter()) {
        validate_capability_shapes(caps)?;
    }
    let mut last_reason = String::new();
    for first in &firsts {
        let mut merged = always.clone();
        for (key, value) in first {
            if merged.contains_key(key) {
                return Err(BidiError::invalid_argument(format!(
                    "capability {key:?} is in both alwaysMatch and firstMatch"
                )));
            }
            merged.insert(key.clone(), value.clone());
        }
        match satisfiable(state, &merged) {
            Ok(capabilities) => return Ok(capabilities),
            Err(reason) => last_reason = reason,
        }
    }
    Err(BidiError::new(
        crate::protocol::error_code::SESSION_NOT_CREATED,
        format!("no capability set can be satisfied: {last_reason}"),
    ))
}

/// Name + type validation for one capability object.
fn validate_capability_shapes(
    caps: &serde_json::Map<String, Value>,
) -> Result<(), BidiError> {
    for (key, value) in caps {
        if key.contains(':') {
            continue; // Vendor extension: ignored, never echoed.
        }
        if !KNOWN_CAPABILITIES.contains(&key.as_str()) {
            return Err(BidiError::invalid_argument(format!(
                "unrecognized capability: {key:?}"
            )));
        }
        let ok = match key.as_str() {
            "browserName" | "browserVersion" | "platformName" | "pageLoadStrategy" => {
                value.is_string()
            }
            "acceptInsecureCerts"
            | "setWindowRect"
            | "strictFileInteractability"
            | "webSocketUrl" => value.is_boolean(),
            "proxy" | "timeouts" => value.is_object(),
            "unhandledPromptBehavior" => value.is_string() || value.is_object(),
            _ => true,
        };
        if !ok {
            return Err(BidiError::invalid_argument(format!(
                "capability {key:?} has the wrong type"
            )));
        }
    }
    Ok(())
}

/// Whether one merged capability set is one Veyra can honor,
/// and if so the honest returned set. `Err(reason)` names the
/// first unsatisfiable capability.
fn satisfiable(
    state: &Arc<ServerState>,
    caps: &serde_json::Map<String, Value>,
) -> Result<Value, String> {
    let version = env!("CARGO_PKG_VERSION");
    if let Some(name) = caps.get("browserName").and_then(|v| v.as_str()) {
        if !name.eq_ignore_ascii_case("veyra") {
            return Err(format!("browserName {name:?} is not veyra"));
        }
    }
    if let Some(want) = caps.get("browserVersion").and_then(|v| v.as_str()) {
        if !version.starts_with(want) {
            return Err(format!("browserVersion {want:?} is not {version}"));
        }
    }
    if let Some(platform) = caps.get("platformName").and_then(|v| v.as_str()) {
        if !platform.eq_ignore_ascii_case(std::env::consts::OS) {
            return Err(format!(
                "platformName {platform:?} is not {}",
                std::env::consts::OS
            ));
        }
    }
    // TLS verification is always on; there is no insecure
    // mode to turn on.
    if caps.get("acceptInsecureCerts").and_then(|v| v.as_bool()) == Some(true) {
        return Err("acceptInsecureCerts true is not supported".to_string());
    }
    if let Some(strategy) = caps.get("pageLoadStrategy").and_then(|v| v.as_str()) {
        if strategy != "normal" {
            return Err(format!(
                "pageLoadStrategy {strategy:?} is not supported (normal only)"
            ));
        }
    }
    if let Some(proxy) = caps.get("proxy").and_then(|v| v.as_object()) {
        if !proxy.is_empty() {
            return Err("proxy is not supported".to_string());
        }
    }
    if caps.get("setWindowRect").and_then(|v| v.as_bool()) == Some(true) {
        return Err("setWindowRect true is not supported (no window)".to_string());
    }
    if caps.get("strictFileInteractability").and_then(|v| v.as_bool()) == Some(true) {
        return Err("strictFileInteractability true is not supported".to_string());
    }
    if let Some(timeouts) = caps.get("timeouts").and_then(|v| v.as_object()) {
        if !timeouts.is_empty() {
            return Err("timeouts are not enforced".to_string());
        }
    }
    // No prompt UI exists; "ignore" (leave prompts alone —
    // Puppeteer's default) is the only behavior there is.
    if let Some(behavior) = caps.get("unhandledPromptBehavior") {
        let default = match behavior {
            Value::String(s) => Some(s.as_str()),
            Value::Object(map) => map.get("default").and_then(|v| v.as_str()),
            _ => None,
        };
        if let Some(default) = default {
            if default != "ignore" {
                return Err(format!(
                    "unhandledPromptBehavior {default:?} is not supported (ignore only)"
                ));
            }
        }
    }
    let mut capabilities = json!({
        "browserName": "veyra",
        "browserVersion": version,
        "platformName": std::env::consts::OS,
        "acceptInsecureCerts": false,
        "pageLoadStrategy": "normal",
        "setWindowRect": false,
        "strictFileInteractability": false,
        "unhandledPromptBehavior": { "default": "ignore" },
    });
    // The session IS on a WebSocket; when the client asked
    // for the URL, return the real endpoint it connected to.
    if caps.get("webSocketUrl").and_then(|v| v.as_bool()) == Some(true) {
        capabilities["webSocketUrl"] = json!(format!(
            "ws://127.0.0.1:{}/session/{}",
            state.port, state.auth_token
        ));
    }
    Ok(capabilities)
}

/// `session.subscribe` / `session.unsubscribe`: record (or
/// remove) the connection's event subscription. `events` may
/// name whole modules ("browsingContext") or single events
/// ("log.entryAdded") — both are stored verbatim; the emit side
/// matches a subscription when the event's method equals the
/// entry OR starts with `entry + "."`. A subscribe for an event
/// the server will never emit is still recorded — the client
/// asked for it, the server remembers it, and the absence of
/// those events is itself honest (the method table says which
/// modules exist). `session.subscribe` to
/// `script.realmCreated` (or to the `script` module) ALSO
/// backfills (M120): the WD's subscribe steps (§7.6.5.2) emit
/// `realmCreated` for every execution-ready realm at
/// priority 2, so a client that subscribes AFTER a worker
/// started still learns about it — the registry is filled
/// from the engine first (`backfill_workers`) and one
/// `realmCreated` event per live worker is returned. The
/// backfill is worker-only: window realms are emitted by
/// target creation (`target_event_to_bidi_events`, `Created`
/// arm) and sandboxes are learned on first evaluate, so
/// they have no live-list to backfill from.
async fn session_subscribe(
    state: &Arc<ServerState>,
    session: &Option<String>,
    params: &Value,
    subscribe: bool,
) -> (Result<Value, BidiError>, Vec<BidiEvent>) {
    let Some(id) = session.as_ref() else {
        return (Err(BidiError::invalid_session_id()), Vec::new());
    };
    // M204 A200-M16: the scope is real now — `contexts` and
    // `userContexts` are validated and enforced at delivery
    // (`filter_subscribed_events`), as unioning registrations
    // (Puppeteer subscribes globally AND per context).
    let events = match parse_string_list(params, "events") {
        Ok(Some(events)) => events,
        Ok(None) => {
            return (
                Err(BidiError::invalid_argument("missing params.events")),
                Vec::new(),
            )
        }
        Err(e) => return (Err(e), Vec::new()),
    };
    let contexts = match parse_string_list(params, "contexts") {
        Ok(v) => v,
        Err(e) => return (Err(e), Vec::new()),
    };
    let user_contexts = match parse_string_list(params, "userContexts") {
        Ok(v) => v,
        Err(e) => return (Err(e), Vec::new()),
    };
    if subscribe {
        // A scoped subscribe names live contexts / user
        // contexts only; an unknown one is the spec's error,
        // not a subscription that silently never fires.
        // (Unsubscribe does not validate liveness — removing a
        // scope whose context already closed must still work.)
        if let Some(contexts) = &contexts {
            let live = live_context_ids(state).await;
            for context in contexts {
                if !live.contains(context) {
                    return (
                        Err(BidiError::new(
                            crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
                            format!("no such browsing context: {context:?}"),
                        )),
                        Vec::new(),
                    );
                }
            }
        }
        if let Some(user_contexts) = &user_contexts {
            let known = state
                .actor
                .list_browser_contexts()
                .await
                .unwrap_or_default();
            for user_context in user_contexts {
                if !known.contains(user_context) {
                    return (
                        Err(BidiError::new(
                            crate::protocol::error_code::NO_SUCH_USER_CONTEXT,
                            format!("no such user context: {user_context:?}"),
                        )),
                        Vec::new(),
                    );
                }
            }
        }
    }
    let found = state.sessions.with_session(id, |s| {
        if subscribe {
            s.subscribe(&events, contexts.clone(), user_contexts.clone());
        } else {
            s.unsubscribe(&events, &contexts, &user_contexts);
        }
    });
    // M245: prompts block only while a session wants
    // userPromptOpened (module subscription counts).
    if found.is_some() {
        let wants = wants_event(state, session, "browsingContext.userPromptOpened");
        if subscribe && wants {
            state.actor.automation_broker().set_enabled(true);
        } else if !subscribe && !wants {
            state.actor.automation_broker().set_enabled(false);
        }
    }
    let result = match found {
        Some(()) => Ok(json!({})),
        None => Err(BidiError::invalid_session_id()),
    };
    // M120: backfill `script.realmCreated` for live workers
    // on subscribe (not on unsubscribe, and only when the
    // session now wants that event — module or exact name).
    let mut backfill = Vec::new();
    if subscribe
        && result.is_ok()
        && wants_event(state, session, "script.realmCreated")
    {
        for (realm, owner, info) in backfill_workers(state).await {
            // Flat `RealmInfo` as the params (see the
            // `getRealms` backfill above).
            backfill.push(BidiEvent::new(
                "script.realmCreated",
                realm_info_for_worker(&info, &realm, &owner),
            ));
        }
    }
    // M179: backfill child-frame contexts + realms on
    // subscribe (frames created before this session
    // subscribed never broadcast to it).
    if subscribe && result.is_ok() {
        let want_context = wants_event(state, session, "browsingContext.contextCreated");
        let want_realm = wants_event(state, session, "script.realmCreated");
        if want_context || want_realm {
            if let Some(targets) = state.actor.list_targets().await {
                for info in targets.iter().filter(|t| t.kind == "page") {
                    let tab_id: u64 = info.target_id.parse().unwrap_or(0);
                    let user_context =
                        info.browser_context_id.as_deref().unwrap_or("default");
                    let frames =
                        state.actor.get_frames(tab_id).await.unwrap_or_default();
                    for frame in &frames {
                        if want_context {
                            backfill.push(BidiEvent::new(
                                "browsingContext.contextCreated",
                                frame_context_info(frame, &frames, user_context, None),
                            ));
                        }
                        if want_realm {
                            backfill.push(BidiEvent::new(
                                "script.realmCreated",
                                realm_info_for_frame(state, frame, user_context),
                            ));
                        }
                    }
                }
            }
        }
    }
    (result, backfill)
}

/// `session.end`: destroy the connection's session (if any) and
/// clear it. Ending an already-ended session is still `{}` — the
/// spec's `session.end` has no failure mode for that. The
/// fail-open (M60) runs first: every pending pause resolves to
/// Continue and every held event flushes unblocked (returned as
/// dispatch events, sent right after the reply), and every
/// target this session armed is disarmed — the engine thread
/// must never block on a pause whose session is gone. Last, the
/// session's preload scripts are pruned (M117) — a later
/// session never sees them.
async fn session_end(
    state: &Arc<ServerState>,
    session: &mut Option<String>,
) -> (Result<Value, BidiError>, Vec<BidiEvent>) {
    let mut events = Vec::new();
    if let Some(id) = session.take() {
        events = resolve_session_intercepts(state, &id);
        state.sessions.end(&id);
        let _ = state.actor.clear_emulation_session(id.clone()).await;
        let _ = state.actor.remove_init_scripts_of_session(id).await;
    }
    (Ok(json!({})), events)
}

/// Fail-open a session's interception state (M60), shared by
/// `session.end` and the connection-close path (`server.rs`):
/// resolve every pending pause to Continue, disarm every target
/// this session armed, and return its held events (unblocked —
/// the caller sends them; on connection close the caller drops
/// them, the sink is dead anyway). Dropping a pending sender
/// would also resolve to Continue (the hook defaults to it on
/// a closed channel), but the explicit send is the documented
/// fail-open. The intercepts themselves die with the session
/// (`SessionStore::end` removes it right after).
pub fn resolve_session_intercepts(
    state: &Arc<ServerState>,
    session_id: &str,
) -> Vec<BidiEvent> {
    let Some((pending, armed, held)) = state.sessions.with_session(session_id, |s| {
        let pending: Vec<PauseDecision> =
            s.pending.drain().map(|(_, (_, _, tx))| tx).collect();
        let armed: Vec<u64> = s.armed_targets.drain().collect();
        let held: Vec<BidiEvent> = s.held.drain().map(|(_, (_, ev))| ev).collect();
        // M61: drop the RR-suppression markers with the
        // session — a marker for a request id this session
        // will never convert again must not linger.
        s.response_started_blocked.clear();
        (pending, armed, held)
    }) else {
        return Vec::new();
    };
    for tx in pending {
        let _ = tx.send(InterceptDecision::cont());
    }
    for target in armed {
        state.actor.set_interception_enabled(target, false);
    }
    // M165 D4: the session's pause matchers die with it —
    // a later pause must not wait for a dead session.
    state
        .actor
        .unregister_pause_matchers_for_session(PauseSide::Bidi, session_id);
    // M245: a dead session must not leave dialogs blocking;
    // a later subscribe re-enables the broker.
    state.actor.automation_broker().set_enabled(false);
    held
}

/// Intercept ids of this session matching a pause on
/// `target_id` for one phase (M61: the `beforeRequestSent`
/// phase + the target covered by the intercept's resolved
/// target list, or the `responseStarted` phase the same way).
/// Empty = no intercept matches — the pause belongs to
/// another session (or the intercept was removed
/// mid-navigation) and this session must auto-continue it
/// without emitting a blocked event.
fn matching_intercept_ids_for_phase(
    state: &Arc<ServerState>,
    session: &Option<String>,
    target_id: u64,
    phase: &str,
) -> Vec<String> {
    let Some(id) = session.as_ref() else {
        return Vec::new();
    };
    state
        .sessions
        .with_session(id, |s| {
            s.intercepts
                .iter()
                .filter(|(_, icpt)| {
                    icpt.phases.iter().any(|p| p == phase) && icpt.targets.contains(&target_id)
                })
                .map(|(iid, _)| iid.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// Whether this session has ANY intercept covering
/// `target_id`, in any phase (M61). `armed_targets` is the
/// union of all of the session's intercepts' targets
/// (recomputed by `rearm_session`), so this is the same set
/// the engine hook is armed for — the hold and the engine
/// consult stay in lockstep.
fn session_arms_target(
    state: &Arc<ServerState>,
    session: &Option<String>,
    target_id: u64,
) -> bool {
    let Some(id) = session.as_ref() else {
        return false;
    };
    state
        .sessions
        .with_session(id, |s| s.armed_targets.contains(&target_id))
        .unwrap_or(false)
}
fn matching_intercept_ids(
    state: &Arc<ServerState>,
    session: &Option<String>,
    target_id: u64,
) -> Vec<String> {
    matching_intercept_ids_for_phase(state, session, target_id, "beforeRequestSent")
}

/// A BiDi phase name as the `InterceptPhase` it pauses
/// (M165): the three phase strings `network.addIntercept`
/// accepts. Any other string is rejected at add time, so
/// `None` here is unreachable in practice.
fn bidi_phase_name(phase: &str) -> Option<InterceptPhase> {
    match phase {
        "beforeRequestSent" => Some(InterceptPhase::Request),
        "responseStarted" => Some(InterceptPhase::Response),
        "authRequired" => Some(InterceptPhase::Auth),
        _ => None,
    }
}

/// Rebuild this BiDi session's pause matchers from its
/// intercepts (M165 D1/D4): unregister every matcher the
/// session holds, then register one matcher per armed
/// target — the matcher answers a phase iff ANY intercept
/// of this session covers that target in that phase (the
/// phase set is snapshotted from the intercepts, so a
/// later `addIntercept` / `removeIntercept` re-runs this
/// function). Runs after every change to the session's
/// intercepts (`rearm_session`, `network_remove_intercept`).
fn refresh_pause_matchers(state: &Arc<ServerState>, session_id: &str) {
    state
        .actor
        .unregister_pause_matchers_for_session(PauseSide::Bidi, session_id);
    let Some(by_target) = state.sessions.with_session(session_id, |s| {
        let mut by_target: HashMap<u64, Vec<InterceptPhase>> = HashMap::new();
        for icpt in s.intercepts.values() {
            for target in &icpt.targets {
                let phases = by_target.entry(*target).or_default();
                for phase in &icpt.phases {
                    if let Some(p) = bidi_phase_name(phase) {
                        if !phases.contains(&p) {
                            phases.push(p);
                        }
                    }
                }
            }
        }
        by_target
    }) else {
        return;
    };
    for (target, phases) in by_target {
        let matcher: PauseMatcher =
            Arc::new(move |q: &PauseQuery| phases.contains(&q.phase));
        state
            .actor
            .register_pause_matcher(target, PauseSide::Bidi, session_id, matcher);
    }
}

/// Recompute a session's armed target set from its intercepts
/// and sync the actor's shared refcount (M50): +1 per newly
/// armed target, −1 per target no longer covered. Sync — the
/// refcount set is written without an engine round-trip — so
/// this runs after any change to the session's intercepts.
/// Each session contributes at most one refcount unit per
/// target (the union, not per intercept), so arming the same
/// target twice and removing one intercept never disarms it
/// while the other still covers it.
fn rearm_session(state: &Arc<ServerState>, session_id: &str) {
    let Some((added, removed)) = state.sessions.with_session(session_id, |s| {
        let new: HashSet<u64> = s
            .intercepts
            .values()
            .flat_map(|i| i.targets.iter().copied())
            .collect();
        let added: Vec<u64> = new.difference(&s.armed_targets).copied().collect();
        let removed: Vec<u64> = s.armed_targets.difference(&new).copied().collect();
        s.armed_targets = new;
        (added, removed)
    }) else {
        return;
    };
    for target in added {
        state.actor.set_interception_enabled(target, true);
    }
    for target in removed {
        state.actor.set_interception_enabled(target, false);
    }
    // M165 D4: the pause matchers ride the same transition
    // — a target armed by an intercept gains a matcher, a
    // target dropped by every intercept loses it.
    refresh_pause_matchers(state, session_id);
}

// ---------------------------------------------------------------------------
// Shared helpers: contexts, realms, values
// ---------------------------------------------------------------------------

/// A browsing-context id is an engine tab id as a string.
fn context_id(target_id: u64) -> String {
    target_id.to_string()
}

/// The CURRENT default window realm id of a browsing context
/// (tab or child frame). M204 A200-M18: `realm-{ctx}` for the
/// first document, `realm-{ctx}g{gen}` after each navigation
/// — a realm id never survives the document it named, and
/// the destroy+create pair on navigation names two different
/// ids (see `target_event_to_bidi_events`).
fn current_realm_id(state: &Arc<ServerState>, context_id: u64) -> String {
    state
        .realm_generations
        .lock()
        .map(|registry| registry.current_id(context_id))
        .unwrap_or_else(|_| format!("realm-{context_id}"))
}

/// Parse a default/frame realm id (`realm-{ctx}` or
/// `realm-{ctx}g{gen}`) into `(context id, generation)`.
/// `None` for sandbox (`realm-{tab}-{n}`), worker
/// (`realm-worker-{n}`), and malformed ids.
fn parse_realm_id(realm: &str) -> Option<(u64, u64)> {
    let rest = realm.strip_prefix("realm-")?;
    if let Some((ctx, generation)) = rest.split_once('g') {
        Some((ctx.parse().ok()?, generation.parse().ok()?))
    } else {
        Some((rest.parse().ok()?, 0))
    }
}

/// Whether `realm` names the CURRENT default realm of its
/// context (a stale pre-navigation id is not current).
fn is_current_realm(state: &Arc<ServerState>, realm: &str) -> bool {
    match parse_realm_id(realm) {
        Some((context_id, generation)) => state
            .realm_generations
            .lock()
            .map(|registry| registry.generation(context_id) == generation)
            .unwrap_or(false),
        None => false,
    }
}

/// Whether a numeric context/realm id names a child frame
/// (M179) rather than a tab.
fn is_frame_id(id: u64) -> bool {
    id >= FRAME_ID_BASE
}

/// The (frame id, owning tab id) a script target names, when
/// it names a child frame (M179): `{context: "<frame id>"}` or
/// `{realm: "realm-<frame id>"}`. `None` for tab/worker/sandbox
/// targets and for dead frame ids (the caller then takes the
/// existing path, which errors honestly).
async fn target_frame(
    state: &Arc<ServerState>,
    params: &Value,
) -> Option<(u64, u64)> {
    let target = params.get("target")?;
    let numeric = if let Some(context) = target.get("context").and_then(|c| c.as_str()) {
        context.parse::<u64>().ok()?
    } else if let Some(realm) = target.get("realm").and_then(|r| r.as_str()) {
        parse_realm_id(realm)?.0
    } else {
        return None;
    };
    if !is_frame_id(numeric) {
        return None;
    }
    let tab_id = state.actor.resolve_frame(numeric).await.flatten();
    let tab_id = tab_id?;
    Some((numeric, tab_id))
}

/// One child frame's `BrowsingContextInfo` (M179), children
/// nested recursively. `depth_left` is the remaining
/// `maxDepth` budget (`None` = unbounded).
fn frame_context_info(
    frame: &FrameInfo,
    frames: &[FrameInfo],
    user_context: &str,
    depth_left: Option<u64>,
) -> Value {
    let children: Vec<Value> = match depth_left {
        Some(0) => Vec::new(),
        _ => frames
            .iter()
            .filter(|f| f.parent_frame_id == frame.frame_id)
            .map(|f| {
                frame_context_info(
                    f,
                    frames,
                    user_context,
                    depth_left.map(|d| d - 1),
                )
            })
            .collect(),
    };
    json!({
        "context": frame.frame_id.to_string(),
        "url": frame.url,
        "children": children,
        "userContext": user_context,
        "originalOpener": null,
        "parent": if frame.parent_frame_id == 0 {
            json!(frame.tab_id.to_string())
        } else {
            json!(frame.parent_frame_id.to_string())
        },
    })
}

/// One child frame's `RealmInfo` (M179): a window realm whose
/// context is the frame's browsing context.
fn realm_info_for_frame(
    state: &Arc<ServerState>,
    frame: &FrameInfo,
    user_context: &str,
) -> Value {
    // M204 A200-M18: the engine's generation is the truth;
    // sync the registry so log-source realm ids agree.
    if let Ok(mut registry) = state.realm_generations.lock() {
        registry.observe(frame.frame_id, frame.generation);
    }
    json!({
        "realm": crate::server::realm_id_at(frame.frame_id, frame.generation),
        "origin": origin_of(&frame.url),
        "type": "window",
        "context": frame.frame_id.to_string(),
        "userContext": user_context,
    })
}

/// The origin of a document URL (`scheme://host[:port]` for
/// http(s), empty for anything else such as `about:blank`).
/// Hand-parsed: no URL dependency for this one string operation.
fn origin_of(url: &str) -> String {
    let Some(after_scheme) = url.split("://").nth(1) else {
        return String::new();
    };
    let host = after_scheme.split('/').next().unwrap_or("");
    let scheme = url.split("://").next().unwrap_or("");
    if host.is_empty() {
        String::new()
    } else {
        format!("{scheme}://{host}")
    }
}

/// Milliseconds since the Unix epoch (BiDi `timestamp`).
fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Whether the connection's session wants `method` events
/// (exact match, or a module subscription whose name is a
/// prefix of the method — `"browsingContext"` matches
/// `"browsingContext.load"`).
fn wants_event(state: &Arc<ServerState>, session: &Option<String>, method: &str) -> bool {
    let Some(id) = session.as_ref() else {
        return false;
    };
    state
        .sessions
        .with_session(id, |s| s.subscribed_to(method))
        .unwrap_or(false)
}

/// Parse an optional `params[name]` list of id strings
/// (M204 A200-M16). Absent → `None`; present must be a
/// non-empty array of strings (`non_empty` also applies to
/// the required `events` list). CDDL for all three subscribe
/// lists is `[+text]`.
fn parse_string_list(
    params: &Value,
    name: &str,
) -> Result<Option<Vec<String>>, BidiError> {
    let Some(value) = params.get(name) else {
        return Ok(None);
    };
    let list = value.as_array().ok_or_else(|| {
        BidiError::invalid_argument(format!("params.{name} must be an array of strings"))
    })?;
    if list.is_empty() {
        return Err(BidiError::invalid_argument(format!(
            "params.{name} must not be empty"
        )));
    }
    let mut out = Vec::with_capacity(list.len());
    for entry in list {
        out.push(
            entry
                .as_str()
                .ok_or_else(|| {
                    BidiError::invalid_argument(format!(
                        "params.{name} entries must be strings"
                    ))
                })?
                .to_string(),
        );
    }
    Ok(Some(out))
}

/// Remember which user context a browsing context belongs to
/// (M204 A200-M16 scope resolution).
fn remember_context_user(state: &Arc<ServerState>, context: &str, user_context: &str) {
    if let Ok(mut cache) = state.context_user_contexts.lock() {
        cache.insert(context.to_string(), user_context.to_string());
    }
}

fn remembered_user_context(state: &Arc<ServerState>, context: &str) -> Option<String> {
    state
        .context_user_contexts
        .lock()
        .ok()
        .and_then(|cache| cache.get(context).cloned())
}

/// Every live browsing-context id (tabs + child frames),
/// refreshing the context→user-context cache on the way.
async fn live_context_ids(state: &Arc<ServerState>) -> HashSet<String> {
    let mut ids = HashSet::new();
    if let Some(targets) = state.actor.list_targets().await {
        for info in targets.iter().filter(|t| t.kind == "page") {
            let user_context = info.browser_context_id.as_deref().unwrap_or("default");
            remember_context_user(state, &info.target_id, user_context);
            ids.insert(info.target_id.clone());
            let tab_id: u64 = info.target_id.parse().unwrap_or(0);
            for frame in state.actor.get_frames(tab_id).await.unwrap_or_default() {
                remember_context_user(state, &frame.frame_id.to_string(), user_context);
                if let Ok(mut registry) = state.realm_generations.lock() {
                    registry.observe(frame.frame_id, frame.generation);
                }
                ids.insert(frame.frame_id.to_string());
            }
        }
    }
    ids
}

/// The (context, user context) an event belongs to, for the
/// subscription scope filter (M204 A200-M16): `params.context`
/// (most events), `params.source.context` (log entries), or
/// the context a `params.realm` names (realmDestroyed carries
/// only the realm). The user context comes from
/// `params.userContext` when present, else the learned cache.
fn event_scope(
    state: &Arc<ServerState>,
    event: &BidiEvent,
) -> (Option<String>, Option<String>) {
    let params = &event.params;
    let mut context = params
        .get("context")
        .and_then(|c| c.as_str())
        .map(str::to_string)
        .or_else(|| {
            params
                .get("source")
                .and_then(|s| s.get("context"))
                .and_then(|c| c.as_str())
                .map(str::to_string)
        });
    if context.is_none() {
        if let Some(realm) = params.get("realm").and_then(|r| r.as_str()) {
            context = realm_context(state, realm);
        }
    }
    let user_context = params
        .get("userContext")
        .and_then(|u| u.as_str())
        .map(str::to_string)
        .or_else(|| context.as_deref().and_then(|c| remembered_user_context(state, c)));
    (context, user_context)
}

/// The browsing context a realm id belongs to: default/frame
/// (`realm-{ctx}[g{gen}]`), sandbox (`realm-{tab}-{n}`), or
/// worker (`realm-worker-{n}`, via the registry).
fn realm_context(state: &Arc<ServerState>, realm: &str) -> Option<String> {
    if let Some((context_id, _)) = parse_realm_id(realm) {
        return Some(context_id.to_string());
    }
    let rest = realm.strip_prefix("realm-")?;
    if rest.starts_with("worker-") {
        return state
            .worker_realms
            .lock()
            .ok()
            .and_then(|registry| registry.by_realm(realm))
            .map(|(tab_id, _, _)| tab_id.to_string());
    }
    let (tab, _n) = rest.split_once('-')?;
    tab.parse::<u64>().ok().map(|tab| tab.to_string())
}

/// Enforce the session's subscription scopes on a batch of
/// generated events (M204 A200-M16): an event is delivered
/// only when some registration covers its method + context +
/// user context. Blocked network events are exempt — a pause
/// must reach the session that owns the intercept or the
/// engine deadlocks; that session asked for the pause by
/// adding the intercept, whatever its event scope says.
fn filter_subscribed_events(
    state: &Arc<ServerState>,
    session: &Option<String>,
    events: Vec<BidiEvent>,
) -> Vec<BidiEvent> {
    let Some(id) = session.as_ref() else {
        return events
            .into_iter()
            .filter(|ev| {
                ev.params.get("isBlocked").and_then(|v| v.as_bool()) == Some(true)
            })
            .collect();
    };
    if !state.sessions.contains(id) {
        // The session ended during the command (`session.end`
        // flushing held events): they were produced for that
        // session; deliver them.
        return events;
    }
    events
        .into_iter()
        .filter(|ev| {
            if ev.params.get("isBlocked").and_then(|v| v.as_bool()) == Some(true) {
                return true;
            }
            let (context, user_context) = event_scope(state, ev);
            state
                .sessions
                .with_session(id, |s| {
                    s.wants(&ev.method, context.as_deref(), user_context.as_deref())
                })
                .unwrap_or(false)
        })
        .collect()
}

/// Extract `params["context"]` as a tab id. A missing or
/// non-numeric context is `invalid argument`; a numeric one
/// that is not a live tab is `no such browsing context`
/// (checked by the caller via `require_target`).
fn parse_context(params: &Value) -> Result<u64, BidiError> {
    let raw = params
        .get("context")
        .and_then(|c| c.as_str())
        .ok_or_else(|| {
            BidiError::invalid_argument("missing params.context (a browsing context id string)")
        })?;
    raw.parse::<u64>().map_err(|_| {
        BidiError::invalid_argument(format!("params.context is not a tab id: {raw:?}"))
    })
}

/// Extract a `script` target — `{context: "..."}` or `{realm:
/// "realm-N"}` (or `{realm: "realm-N-M"}` for a registered
/// sandbox, M107) — as a tab id. The `context` branch stays
/// first: a `sandbox` on a context target is silently ignored
/// at execution (the sandbox is a named alias onto the tab's
/// single Boa global — plan §2.6); the LEARNED registration
/// happens in `script_evaluate` / `script_call_function`, not
/// here. A `sandbox` with no `context` and no `realm` matches
/// neither the WD's `ContextTarget` nor `RealmTarget` — it is
/// `invalid argument`. An unknown `realm-N-M` is `invalid
/// argument` too (the WD's "get a realm from a target" leaves
/// the unknown-realm error code unsettled — "This has the wrong
/// error code" — and `invalid argument` matches the existing
/// unknown-realm branch).
fn parse_script_target(state: &Arc<ServerState>, params: &Value) -> Result<u64, BidiError> {
    let target = params
        .get("target")
        .ok_or_else(|| BidiError::invalid_argument("missing params.target"))?;
    if let Some(context) = target.get("context").and_then(|c| c.as_str()) {
        return context.parse::<u64>().map_err(|_| {
            BidiError::invalid_argument(format!("target.context is not a tab id: {context:?}"))
        });
    }
    if let Some(realm) = target.get("realm").and_then(|r| r.as_str()) {
        if let Some(num) = realm.strip_prefix("realm-") {
            // M120: `realm-worker-<n>` — a registered worker
            // realm; resolves to its OWNING tab id (the worker
            // id itself comes from `target_worker`).
            if let Some(n) = num.strip_prefix("worker-") {
                let _n: u64 = n.parse().map_err(|_| {
                    BidiError::invalid_argument(format!(
                        "target.realm is not a Veyra realm: {realm:?}"
                    ))
                })?;
                if let Some((tab_id, _, _)) = state
                    .worker_realms
                    .lock()
                    .ok()
                    .and_then(|r| r.by_realm(realm))
                {
                    return Ok(tab_id);
                }
                return Err(BidiError::invalid_argument(format!(
                    "target.realm is not a registered Veyra realm: {realm:?}"
                )));
            }
            // `realm-N` (default realm) or `realm-N-M` (a
            // registered sandbox of tab N, M107).
            if let Some((tab, n)) = num.split_once('-') {
                let tab_id: u64 = tab.parse().map_err(|_| {
                    BidiError::invalid_argument(format!(
                        "target.realm is not a Veyra realm: {realm:?}"
                    ))
                })?;
                let n: u64 = n.parse().map_err(|_| {
                    BidiError::invalid_argument(format!(
                        "target.realm is not a Veyra realm: {realm:?}"
                    ))
                })?;
                if state
                    .sandbox_realms
                    .lock()
                    .map(|r| r.by_n(tab_id, n).is_some())
                    .unwrap_or(false)
                {
                    return Ok(tab_id);
                }
                return Err(BidiError::invalid_argument(format!(
                    "target.realm is not a registered Veyra realm: {realm:?}"
                )));
            }
            // `realm-N` / `realm-Ng<gen>` (default realm).
            // M204 A200-M18: a stale pre-navigation id is
            // `invalid argument`, not a silent evaluate in
            // the new document.
            let (context_id, _generation) = parse_realm_id(realm).ok_or_else(|| {
                BidiError::invalid_argument(format!(
                    "target.realm is not a Veyra realm: {realm:?}"
                ))
            })?;
            if !is_current_realm(state, realm) {
                return Err(BidiError::invalid_argument(format!(
                    "target.realm is not a live realm (destroyed by navigation): {realm:?}"
                )));
            }
            return Ok(context_id);
        }
        return Err(BidiError::invalid_argument(format!(
            "target.realm is not a Veyra realm: {realm:?}"
        )));
    }
    if target.get("sandbox").is_some() {
        return Err(BidiError::invalid_argument(
            "target.sandbox requires target.context (a sandbox alone is neither a ContextTarget nor a RealmTarget)",
        ));
    }
    Err(BidiError::invalid_argument(
        "target needs context, realm or sandbox",
    ))
}

/// The `sandbox` name on a `{context, sandbox}` target, if one
/// is present and usable. An empty string means the DEFAULT
/// realm (WD "get a realm from a navigable" step 2: sandbox
/// null or empty → the active document's realm), so it is
/// treated as no sandbox. A non-string `sandbox` does not match
/// the WD's `ContextTarget` (`sandbox: text`) — `invalid
/// argument`.
fn target_sandbox(params: &Value) -> Result<Option<String>, BidiError> {
    let Some(target) = params.get("target") else {
        return Ok(None);
    };
    match target.get("sandbox") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.is_empty() => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(BidiError::invalid_argument(
            "target.sandbox must be a string",
        )),
    }
}

/// The sandbox NAME a script command runs in (M111): a
/// `{context, sandbox}` target names it directly (see
/// `target_sandbox`); a `{realm: "realm-<tab>-<n>"}` target
/// names it via the registry (`name_by_n`); anything else is
/// the default realm (`None`). Called AFTER `parse_script_target`
/// (which already validated the target shape, so a `realm-N-M`
/// target always resolves to a registered name here).
fn target_sandbox_name(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Option<String>, BidiError> {
    if let Some(name) = target_sandbox(params)? {
        return Ok(Some(name));
    }
    let Some(target) = params.get("target") else {
        return Ok(None);
    };
    let Some(realm) = target.get("realm").and_then(|r| r.as_str()) else {
        return Ok(None);
    };
    let Some(num) = realm.strip_prefix("realm-") else {
        return Ok(None);
    };
    // M120: a worker realm is never a sandbox — a
    // `realm-worker-<n>` target resolves via `target_worker`,
    // not here (its middle segment is not a tab id).
    if num.starts_with("worker-") {
        return Ok(None);
    }
    let Some((tab, n)) = num.split_once('-') else {
        return Ok(None); // `realm-N` is the default realm
    };
    let tab_id: u64 = tab.parse().map_err(|_| {
        BidiError::invalid_argument(format!("target.realm is not a Veyra realm: {realm:?}"))
    })?;
    let n: u64 = n.parse().map_err(|_| {
        BidiError::invalid_argument(format!("target.realm is not a Veyra realm: {realm:?}"))
    })?;
    Ok(state
        .sandbox_realms
        .lock()
        .ok()
        .and_then(|r| r.name_by_n(tab_id, n)))
}

/// The (owning tab id, engine worker id) a script command runs
/// in (M120): a `{realm: "realm-worker-<n>"}` target names it
/// via the `WorkerRegistry`; anything else is not a worker
/// target (`None`). Called AFTER `parse_script_target` (which
/// already validated the target shape, so a `realm-worker-<n>`
/// target always resolves to a registered worker here).
fn target_worker(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Option<(u64, u64)>, BidiError> {
    let Some(target) = params.get("target") else {
        return Ok(None);
    };
    let Some(realm) = target.get("realm").and_then(|r| r.as_str()) else {
        return Ok(None);
    };
    let Some(num) = realm.strip_prefix("realm-worker-") else {
        return Ok(None);
    };
    let _n: u64 = num.parse().map_err(|_| {
        BidiError::invalid_argument(format!("target.realm is not a Veyra realm: {realm:?}"))
    })?;
    Ok(state
        .worker_realms
        .lock()
        .ok()
        .and_then(|r| r.by_realm(realm))
        .map(|(tab_id, worker_id, _)| (tab_id, worker_id)))
}

/// Register every live worker the engine knows (M120): the
/// backfill for `getRealms` and `session.subscribe` — a worker
/// created while no BiDi client was connected never broadcast
/// to this server, so the registry learns it from the engine
/// instead. Returns the `(realm id, owner realm id, owning
/// tab's TargetInfo)` triples for the registered workers (in
/// engine order), so the callers can emit `realmCreated`
/// events without a second lookup. Idempotent: an
/// already-registered worker returns its existing realm id.
async fn backfill_workers(state: &Arc<ServerState>) -> Vec<(String, String, TargetInfo)> {
    let Some(targets) = state.actor.list_targets().await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for t in &targets {
        if t.kind != "worker" {
            continue;
        }
        let target_id: u64 = t.target_id.parse().unwrap_or(0);
        let Some(Some((tab_id, worker_id))) =
            state.actor.resolve_worker_target(target_id).await
        else {
            continue;
        };
        let realm = match state.worker_realms.lock() {
            Ok(mut registry) => registry.get_or_create(target_id, tab_id, worker_id),
            Err(_) => continue,
        };
        // The owner is always the owning tab's default window
        // realm; the tab's TargetInfo carries the origin.
        let owner = current_realm_id(state, tab_id);
        let Some(tab_info) = targets
            .iter()
            .find(|info| info.target_id.parse::<u64>().unwrap_or(0) == tab_id)
        else {
            continue;
        };
        out.push((realm, owner, tab_info.clone()));
    }
    out
}

/// The realm id a script command's console / error events are
/// stamped with (M111): the sandbox realm id when the command
/// ran in a sandbox (registered by the learn step before the
/// evaluate), else the default realm id.
fn realm_for_sandbox(
    state: &Arc<ServerState>,
    target_id: u64,
    sandbox: &Option<String>,
) -> String {
    match sandbox {
        Some(name) => state
            .sandbox_realms
            .lock()
            .ok()
            .and_then(|r| r.get(target_id, name))
            .unwrap_or_else(|| current_realm_id(state, target_id)),
        None => current_realm_id(state, target_id),
    }
}

/// Learn a sandbox from a `{context, sandbox}` evaluate /
/// callFunction target (M107, plan §2.3 — REQUIRED for the
/// Puppeteer gate, since Puppeteer never sends `createRealm`):
/// on first sight of the pair, register it and return the
/// `script.realmCreated` event (with `sandbox`) to ride along
/// with the command's response events. A known sandbox returns
/// `None` — no second event. Gated by the session's
/// subscription, like every other event.
fn learn_sandbox_event(
    state: &Arc<ServerState>,
    session: &Option<String>,
    info: &TargetInfo,
    sandbox: &str,
) -> Option<BidiEvent> {
    let target_id: u64 = info.target_id.parse().unwrap_or(0);
    let (realm_id, is_new) = state
        .sandbox_realms
        .lock()
        .ok()
        .map(|mut r| r.get_or_create(target_id, sandbox))?;
    if !is_new || !wants_event(state, session, "script.realmCreated") {
        return None;
    }
    Some(BidiEvent::new(
        "script.realmCreated",
        realm_info_for(info, &realm_id, Some(sandbox)),
    ))
}

/// Load a live target or fail with `no such browsing context`.
async fn require_target(
    state: &Arc<ServerState>,
    target_id: u64,
) -> Result<TargetInfo, BidiError> {
    match state.actor.get_target(target_id).await {
        Some(Some(info)) => Ok(info),
        _ => Err(BidiError::new(
            crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
            format!("no such browsing context: {target_id}"),
        )),
    }
}

/// One `BrowsingContextInfo` for `getTree` / `contextCreated`.
/// One `BrowsingContextInfo` for `getTree` / `contextCreated`.
/// Flat, per the spec (`ContextCreated.params` IS the `Info`
/// object — NOT `{"context": <Info>}`; Puppeteer reads
/// `info.context` as the id string straight off the params, and
/// a nested object breaks `newPage()`). `originalOpener` is
/// the opener browsing context for popup tabs (M214; frame id
/// when opened from an iframe), null otherwise. `clientWindow`
/// is ABSENT: Veyra has no window concept (no UI/shell), and
/// inventing an id would be a lie — recorded in
/// `docs/BIDI_EVALUATION.md` §8.
fn context_info(info: &TargetInfo) -> Value {
    json!({
        "context": info.target_id,
        "url": info.url,
        "children": [],
        // M42: the tab's real user context (was hardcoded
        // `"default"` before contexts existed).
        "userContext": info.browser_context_id.as_deref().unwrap_or("default"),
        "originalOpener": info.opener_context_id,
    })
}

/// One `RealmInfo` for `getRealms` / `realmCreated`, for a
/// named realm id. The `sandbox` field is present ONLY for
/// sandboxed entries — the default realm's shape is unchanged
/// (exactly as the spec shapes it).
fn realm_info_for(info: &TargetInfo, realm: &str, sandbox: Option<&str>) -> Value {
    let mut value = json!({
        "realm": realm,
        "origin": origin_of(&info.url),
        "type": "window",
        "context": info.target_id,
        // M155: same value rule as `context_info` — the
        // owning user context, "default" when none.
        "userContext": info.browser_context_id.as_deref().unwrap_or("default"),
    });
    if let Some(name) = sandbox {
        value["sandbox"] = json!(name);
    }
    value
}

/// One `RealmInfo` for `getRealms` / `realmCreated`.
fn realm_info(state: &Arc<ServerState>, info: &TargetInfo) -> Value {
    let target_id: u64 = info.target_id.parse().unwrap_or(0);
    realm_info_for(info, &current_realm_id(state, target_id), None)
}

/// One `DedicatedWorkerRealmInfo` for `getRealms` /
/// `realmCreated` (M120; WD §7.6.3.11): the `owners` array is
/// REQUIRED and holds exactly the owning window realm id.
/// `context` is the OWNING browsing context (the tab), and
/// `origin` is the worker script's origin (same-origin with
/// the page in Tier 1, so the tab's origin — derived from the
/// tab's `TargetInfo` — is the same value).
fn realm_info_for_worker(info: &TargetInfo, realm: &str, owner_realm: &str) -> Value {
    json!({
        "realm": realm,
        "origin": origin_of(&info.url),
        "type": "dedicated-worker",
        "context": info.target_id,
        "owners": [owner_realm],
    })
}

/// Map a host `JsValue` to a BiDi `RemoteValue`, honestly:
/// primitives carry `type` + `value`; `undefined`/`null` carry
/// only `type`; special numbers (`NaN`, `±Infinity`, `-0`) use
/// a STRING `value` — BiDi has no `unserializableValue` (WPT:
/// `Number.NaN` → `{"type": "number", "value": "NaN"}`).
/// Objects carry a REAL resolvable `handle` (the Boa object id)
/// — no `value`, no fabricated description. With
/// `result_ownership == "none"` the handle is omitted (the
/// client asked for no reference to the object).
fn js_value_to_remote_value(
    value: &JsValue,
    result_ownership_root: bool,
    serialized: Option<Value>,
) -> Value {
    match value {
        JsValue::Undefined => json!({ "type": "undefined" }),
        JsValue::Null => json!({ "type": "null" }),
        JsValue::Bool(b) => json!({ "type": "boolean", "value": b }),
        JsValue::Number(n) => {
            if n.is_nan() {
                json!({ "type": "number", "value": "NaN" })
            } else if *n == f64::INFINITY {
                json!({ "type": "number", "value": "Infinity" })
            } else if *n == f64::NEG_INFINITY {
                json!({ "type": "number", "value": "-Infinity" })
            } else if *n == 0.0 && n.is_sign_negative() {
                json!({ "type": "number", "value": "-0" })
            } else if n.fract() == 0.0 && *n >= i64::MIN as f64 && *n <= i64::MAX as f64 {
                // Integral floats serialize as JSON integers
                // (`2`, not `2.0`) — what real browsers emit, and
                // what `serde_json::json!(2)` compares equal to.
                json!({ "type": "number", "value": *n as i64 })
            } else {
                json!({ "type": "number", "value": n })
            }
        }
        JsValue::String(s) => json!({ "type": "string", "value": s }),
        // M214: BiDi BigInt RemoteValue.
        JsValue::BigInt(s) => json!({ "type": "bigint", "value": s }),
        JsValue::Object(id) => {
            // An inline-serialized value (M23) replaces the bare
            // handle-only object; `maybe_serialize_result` already
            // attached the handle when `result_ownership_root`.
            if let Some(serialized) = serialized {
                serialized
            } else if result_ownership_root {
                json!({ "type": "object", "handle": id.to_string() })
            } else {
                json!({ "type": "object" })
            }
        }
    }
}

/// A typed serialized tree (from `BoaRuntime::serialize_object`,
/// M214) as a BiDi RemoteValue: arrays →
/// `{"type": "array", "value": [...]}`, objects →
/// `{"type": "object", "value": [[key, value], ...]}`,
/// primitives (incl. nested BigInt) → their RemoteValue form.
/// Numbers are always finite here (non-finite became `null`
/// during serialization).
fn json_to_remote_value(json: &veyra_engine_api::SerializedValue) -> Value {
    use veyra_engine_api::SerializedValue as SV;
    match json {
        SV::Null => json!({ "type": "null" }),
        SV::Bool(b) => json!({ "type": "boolean", "value": b }),
        // Numbers keep f64 form (7.0) — the pre-M214 JSON
        // tree shape clients/tests already observe.
        SV::Number(n) => json!({ "type": "number", "value": n }),
        SV::String(s) => json!({ "type": "string", "value": s }),
        SV::BigInt(s) => json!({ "type": "bigint", "value": s }),
        SV::Array(items) => {
            json!({ "type": "array", "value": items.iter().map(json_to_remote_value).collect::<Vec<_>>() })
        }
        SV::Object(pairs) => {
            json!({ "type": "object", "value": pairs.iter().map(|(k, v)| json!([k, json_to_remote_value(v)])).collect::<Vec<_>>() })
        }
    }
}

/// Try to serialize an object result inline (M23). Returns the
/// complete RemoteValue for the object (inline `value`, plus a
/// `handle` when `ownership_root`), or `None` to keep the M22
/// handle-only behaviour. `max_depth`: `Some(0)` (e.g.
/// Puppeteer's `evaluateHandle`, which sends `maxObjectDepth: 0`)
/// serializes nothing — handle only, even with root ownership.
/// `None` (absent) means the spec's unbounded default; the
/// runtime caps the effective depth at 512 and the node count at
/// 100k, so a cyclic or hostile value terminates in a fallback
/// instead of hanging the engine thread.
async fn maybe_serialize_result(
    state: &Arc<ServerState>,
    target_id: u64,
    id: JsObjectId,
    ownership_root: bool,
    max_depth: Option<u32>,
    sandbox: Option<&str>,
) -> Option<Value> {
    let depth = match max_depth {
        Some(0) => return None,
        Some(d) => d,
        None => u32::MAX,
    };
    let json = state
        .actor
        .serialize_object(target_id, id, depth, sandbox.map(|s| s.to_string()))
        .await
        .flatten()?;
    let mut remote = json_to_remote_value(&json);
    if ownership_root {
        if let Some(obj) = remote.as_object_mut() {
            obj.insert("handle".to_string(), json!(id.to_string()));
        }
    }
    Some(remote)
}

/// The worker analogue of `maybe_serialize_result` (M120):
/// serialize in the worker runtime.
async fn maybe_serialize_result_worker(
    state: &Arc<ServerState>,
    tab_id: u64,
    worker_id: u64,
    id: JsObjectId,
    ownership_root: bool,
    max_depth: Option<u32>,
) -> Option<Value> {
    let depth = match max_depth {
        Some(0) => return None,
        Some(d) => d,
        None => u32::MAX,
    };
    let json = state
        .actor
        .serialize_object_worker(tab_id, worker_id, id, depth)
        .await
        .flatten()?;
    let mut remote = json_to_remote_value(&json);
    if ownership_root {
        if let Some(obj) = remote.as_object_mut() {
            obj.insert("handle".to_string(), json!(id.to_string()));
        }
    }
    Some(remote)
}

/// A BiDi node reference (`{type: 'node', sharedId}`) to a
/// `CallArgument::NodeSharedId` — for `script.callFunction`
/// `this` and arguments (M53). A node value carrying a
/// `handle` takes the existing handle path instead (the
/// caller falls through to it — equivalent, the handle names
/// the same node); a node with neither is `invalid argument`.
/// Returns `Ok(None)` when the value is not a node reference
/// at all.
fn node_ref_to_call_arg(value: &Value) -> Result<Option<CallArgument>, BidiError> {
    if value.get("type").and_then(|t| t.as_str()) != Some("node") {
        return Ok(None);
    }
    // M111: a node reference resolves by sharedId — the
    // realm-independent identity — even when a handle is also
    // present. Puppeteer sends both (the handle names a wrapper
    // in the ORIGINATING realm, which may not exist in the realm
    // this call runs in: `page.$` passes the main-realm
    // document handle into its internal sandbox realm's
    // querySelector). A handle-only node reference (no
    // sharedId) still falls through to the handle path below:
    // it IS realm-scoped.
    match value.get("sharedId").and_then(|s| s.as_str()) {
        Some(shared) => Ok(Some(CallArgument::NodeSharedId(shared.to_string()))),
        None => {
            if value.get("handle").is_some() {
                return Ok(None);
            }
            Err(BidiError::invalid_argument(
                "node reference needs sharedId or handle",
            ))
        }
    }
}

/// A BiDi `LocalValue` argument to a `CallArgument` (for
/// `script.callFunction`). Primitives → `Value`; a `{handle}`
/// reference → `ObjectId`; composites (array / object / date /
/// regexp / bigint) → `Json`, a JS source literal produced by
/// `local_value_to_js_literal` and materialized in the page —
/// the structure the client serialized reaches the page exactly.
/// A `channel` / `function` / `symbol` argument cannot be
/// materialized: `unsupported operation`, honestly.
fn local_value_to_call_arg(value: &Value) -> Result<CallArgument, BidiError> {
    // M53: a node reference resolves by sharedId
    // (engine-side) — including when a handle is also present
    // (M111: the handle names a wrapper in the originating
    // realm; the sharedId is the realm-independent identity).
    // A handle-only node reference falls through to the handle
    // path below.
    if let Some(node_arg) = node_ref_to_call_arg(value)? {
        return Ok(node_arg);
    }
    if let Some(handle) = value.get("handle").and_then(|h| h.as_str()) {
        let id: JsObjectId = handle.parse().map_err(|_| {
            BidiError::invalid_argument(format!("argument handle is not an object id: {handle:?}"))
        })?;
        return Ok(CallArgument::ObjectId(id));
    }
    let kind = value.get("type").and_then(|t| t.as_str()).unwrap_or("");
    match kind {
        "undefined" => Ok(CallArgument::Value(JsValue::Undefined)),
        "null" => Ok(CallArgument::Value(JsValue::Null)),
        "boolean" => Ok(CallArgument::Value(JsValue::Bool(
            value.get("value").and_then(|v| v.as_bool()).unwrap_or(false),
        ))),
        "string" => Ok(CallArgument::Value(JsValue::String(
            value
                .get("value")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        ))),
        "number" => {
            let n = match value.get("value") {
                Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
                Some(Value::String(s)) => match s.as_str() {
                    "NaN" => f64::NAN,
                    "Infinity" => f64::INFINITY,
                    "-Infinity" => f64::NEG_INFINITY,
                    "-0" => -0.0,
                    _ => {
                        return Err(BidiError::invalid_argument(format!(
                            "number argument has an unknown special value: {s:?}"
                        )))
                    }
                },
                _ => {
                    return Err(BidiError::invalid_argument(
                        "number argument needs a value",
                    ))
                }
            };
            Ok(CallArgument::Value(JsValue::Number(n)))
        }
        "bigint" => {
            let digits = value
                .get("value")
                .and_then(|v| v.as_str())
                .ok_or_else(|| BidiError::invalid_argument("bigint argument needs a value"))?;
            Ok(CallArgument::Json(format!("{digits}n")))
        }
        "array" | "object" | "date" | "regexp" => {
            let literal = local_value_to_js_literal(value)?;
            Ok(CallArgument::Json(literal))
        }
        _ => Err(BidiError::new(
            crate::protocol::error_code::UNSUPPORTED_OPERATION,
            format!("cannot pass a {kind:?} value as a callFunction argument"),
        )),
    }
}

/// A BiDi `LocalValue` to a JS source literal (for composites).
/// Primitives use their JSON form; special numbers and bigints
/// use their JS literal form (`NaN`, `123n`); dates and regexps
/// use their constructors. Anything else is `unsupported
/// operation` — the caller reports it, nothing is faked.
fn local_value_to_js_literal(value: &Value) -> Result<String, BidiError> {
    let kind = value.get("type").and_then(|t| t.as_str()).unwrap_or("");
    let unsupported = |kind: &str| {
        BidiError::new(
            crate::protocol::error_code::UNSUPPORTED_OPERATION,
            format!("cannot materialize a {kind:?} value in the page"),
        )
    };
    match kind {
        "undefined" => Ok("undefined".to_string()),
        "null" => Ok("null".to_string()),
        "boolean" => Ok(value
            .get("value")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            .to_string()),
        "string" => Ok(serde_json::to_string(
            value.get("value").and_then(|v| v.as_str()).unwrap_or(""),
        )
        .expect("a string always serializes")),
        "number" => match value.get("value") {
            Some(Value::Number(n)) => Ok(n.to_string()),
            Some(Value::String(s)) => Ok(s.clone()),
            _ => Err(BidiError::invalid_argument("number value needs a value")),
        },
        "bigint" => Ok(format!(
            "{}n",
            value.get("value").and_then(|v| v.as_str()).unwrap_or("0")
        )),
        "array" => {
            let items = value
                .get("value")
                .and_then(|v| v.as_array())
                .ok_or_else(|| BidiError::invalid_argument("array value needs a value"))?;
            let mut parts = Vec::with_capacity(items.len());
            for item in items {
                parts.push(local_value_to_js_literal(item)?);
            }
            Ok(format!("[{}]", parts.join(",")))
        }
        "object" => {
            // BiDi LocalValue object: value is [[key, value], ...]
            // pairs (Puppeteer 26 sends the spec shape; a plain
            // JSON object map is also accepted for older clients).
            let mut parts = Vec::new();
            match value.get("value") {
                Some(Value::Array(pairs)) => {
                    for pair in pairs {
                        let pair = pair.as_array().filter(|p| p.len() == 2).ok_or_else(|| {
                            BidiError::invalid_argument("object value pairs need [key, value]")
                        })?;
                        let key = match &pair[0] {
                            Value::String(k) => serde_json::to_string(k).expect("a key always serializes"),
                            other if other.get("type").and_then(|t| t.as_str()) == Some("string") => {
                                serde_json::to_string(other.get("value").and_then(|v| v.as_str()).unwrap_or(""))
                                    .expect("a key always serializes")
                            }
                            other => format!("[{}]", local_value_to_js_literal(other)?),
                        };
                        parts.push(format!("{}:{}", key, local_value_to_js_literal(&pair[1])?));
                    }
                }
                Some(Value::Object(map)) => {
                    for (k, v) in map {
                        let key = serde_json::to_string(k).expect("a key always serializes");
                        parts.push(format!("{}:{}", key, local_value_to_js_literal(v)?));
                    }
                }
                _ => return Err(BidiError::invalid_argument("object value needs a value")),
            }
            Ok(format!("{{{}}}", parts.join(",")))
        }
        "date" => {
            let iso = value
                .get("value")
                .and_then(|v| v.as_str())
                .ok_or_else(|| BidiError::invalid_argument("date value needs a value"))?;
            Ok(format!(
                "new Date({})",
                serde_json::to_string(iso).expect("a string always serializes")
            ))
        }
        "regexp" => {
            let pattern = value
                .get("value")
                .and_then(|v| v.get("pattern"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| BidiError::invalid_argument("regexp value needs a pattern"))?;
            let flags = value
                .get("value")
                .and_then(|v| v.get("flags"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            Ok(format!(
                "new RegExp({}, {})",
                serde_json::to_string(pattern).expect("a string always serializes"),
                serde_json::to_string(flags).expect("a string always serializes")
            ))
        }
        _ => Err(unsupported(kind)),
    }
}

/// Map a thrown `JsError` to BiDi `exceptionDetails` (a RESULT
/// — the `script.evaluate` / `callFunction` command itself
/// succeeded, the expression threw). `exception` is
/// `{"type": "error"}`: no live error object is retained, so no
/// `handle` is claimed; `text` is `"Uncaught"` (the spec's
/// shape); line/column come from `JsError.line`/`column`
/// (1-based, populated by `boa_error_to_js` from Boa's message
/// via `parse_boa_error_position`, M128), converted to 0-based
/// here — (0, 0) when absent, never fabricated. M131: the old
/// message-parse helper (`parse_boa_position`, searching for
/// `" at:"`) matched NO observed Boa 0.22.0 message shape, so
/// every throw reported (0, 0); it was deleted.
fn js_error_to_exception_details(err: &JsError, url: Option<&str>) -> Value {
    let line = err.line.map_or(0, |l| l.saturating_sub(1));
    let col = err.column.map_or(0, |c| c.saturating_sub(1));
    let mut details = json!({
        "exception": { "type": "error" },
        "text": "Uncaught",
        "lineNumber": line,
        "columnNumber": col,
    });
    if let Some(url) = url {
        details["url"] = Value::String(url.to_string());
    }
    // The message itself has nowhere honest to go in the spec
    // shape (no `description` on a RemoteValue, no `message`
    // field on ExceptionDetails) — it is NOT dropped silently:
    // see BIDI_EVALUATION.md §8.
    let _ = &err.message;
    details
}

/// The (serialized, node) pair for an object outcome (M53 Tier
/// 2): when the result object wraps a DOM node and the client
/// owns the result (root ownership), the node shape wins
/// (`{type: 'node', sharedId, handle, value}`); otherwise the
/// M23 serialization (or the handle-only form). With `none`
/// ownership the node shape is NOT used — the node would carry
/// no usable reference, so the existing object behaviour stands.
async fn object_result_forms(
    state: &Arc<ServerState>,
    target_id: u64,
    id: JsObjectId,
    ownership_root: bool,
    max_depth: Option<u32>,
    sandbox: Option<&str>,
) -> (Option<Value>, Option<Value>) {
    if !ownership_root {
        let serialized = maybe_serialize_result(
            state,
            target_id,
            id,
            ownership_root,
            max_depth,
            sandbox,
        )
        .await;
        return (serialized, None);
    }
    let node_value = state
        .actor
        .bidi_node_for_object(target_id, id, sandbox.map(|s| s.to_string()))
        .await
        .flatten();
    if node_value.is_some() {
        return (None, node_value);
    }
    let serialized = maybe_serialize_result(
        state,
        target_id,
        id,
        ownership_root,
        max_depth,
        sandbox,
    )
    .await;
    (serialized, None)
}

/// The worker analogue of `object_result_forms` (M120): no
/// node check (a worker has no DOM nodes to resolve), the
/// object serializes in the worker runtime.
async fn object_result_forms_worker(
    state: &Arc<ServerState>,
    tab_id: u64,
    worker_id: u64,
    id: JsObjectId,
    ownership_root: bool,
    max_depth: Option<u32>,
) -> (Option<Value>, Option<Value>) {
    let serialized = maybe_serialize_result_worker(
        state,
        tab_id,
        worker_id,
        id,
        ownership_root,
        max_depth,
    )
    .await;
    (serialized, None)
}

/// The frame analogue of `object_result_forms` (M179): the
/// node check and the serialization run in the frame realm.
async fn object_result_forms_frame(
    state: &Arc<ServerState>,
    frame_id: u64,
    id: JsObjectId,
    ownership_root: bool,
    max_depth: Option<u32>,
) -> (Option<Value>, Option<Value>) {
    // M184: maxDomDepth 0 must still yield the node shape
    // (evaluateHandle) — mirror object_result_forms.
    let depth = max_depth.unwrap_or(u32::MAX);
    if ownership_root {
        let node_value = state
            .actor
            .bidi_node_for_object_frame(frame_id, id)
            .await
            .flatten();
        if node_value.is_some() {
            return (None, node_value);
        }
    }
    let serialized = match state
        .actor
        .serialize_object_frame(frame_id, id, depth)
        .await
        .flatten()
    {
        Some(json) => {
            let mut remote = json_to_remote_value(&json);
            if ownership_root {
                if let Some(obj) = remote.as_object_mut() {
                    obj.insert("handle".to_string(), json!(id.to_string()));
                }
            }
            Some(remote)
        }
        None => None,
    };
    (serialized, None)
}

/// An `EvaluateOutcome` to a BiDi `script.evaluate` /
/// `callFunction` result: `{"type": "success", "result":
/// RemoteValue}` or `{"type": "exception", "exceptionDetails"}`.
/// Host errors (exact messages from the runtime/engine — the call
/// never ran as JS) are NOT exceptions: the caller maps them to
/// a transport-level BiDi error instead (same list as M21).
fn evaluate_outcome_to_result(
    outcome: &EvaluateOutcome,
    result_ownership_root: bool,
    serialized: Option<Value>,
) -> Result<Value, BidiError> {
    match &outcome.result {
        Ok(value) => Ok(json!({
            "type": "success",
            "result": js_value_to_remote_value(value, result_ownership_root, serialized),
        })),
        Err(err) => {
            if is_host_error(&err.message) {
                // M53: a stale node sharedId is the wire's
                // `no such handle`, not `invalid argument`.
                if let Some(rest) = err.message.strip_prefix("no such handle: ") {
                    return Err(BidiError::new(
                        crate::protocol::error_code::NO_SUCH_HANDLE,
                        format!("no such handle: {rest}"),
                    ));
                }
                Err(BidiError::invalid_argument(err.message.clone()))
            } else {
                Ok(json!({
                    "type": "exception",
                    "exceptionDetails": js_error_to_exception_details(err, Some(&outcome.url)),
                }))
            }
        }
    }
}

/// Host errors: the call never ran as JS (stale handle, not a
/// function, no runtime, promise never settled, no such target).
/// Same exact-message list as M21 — a page throwing an error
/// whose message exactly equals one of these strings would be
/// misclassified (vanishingly unlikely; consequence is an
/// `invalid argument` instead of an exception result).
fn is_host_error(message: &str) -> bool {
    matches!(
        message,
        "Could not find object with given id"
            | "functionDeclaration did not evaluate to a function"
            | "no JavaScript runtime: no document loaded"
            | "promise did not settle after draining jobs"
            // M120: a node reference passed to a worker
            // callFunction — the call never ran as JS.
            | "node references are not available in worker realms"
    ) || message.starts_with("no such target: ")
        || message.starts_with("no such handle: ")
        || message.starts_with("no such worker: ")
}

/// Console entries a command produced → `log.entryAdded` events
/// (only when the session subscribed to `log` / `log.entryAdded`).
/// `type: "console"`, `method` is the console method name,
/// `args` carries the one message string (the engine keeps a
/// single message per entry — same as M21's `consoleAPICalled`
/// mapping). `realm`/`context` name the live realm: the entries
/// came from this tab's document.
fn console_to_log_events(
    state: &Arc<ServerState>,
    session: &Option<String>,
    target_id: u64,
    realm: &str,
    entries: &[veyra_engine_api::ConsoleEntry],
) -> Vec<BidiEvent> {
    if entries.is_empty() || !wants_event(state, session, "log.entryAdded") {
        return Vec::new();
    }
    let context = context_id(target_id);
    entries
        .iter()
        .map(|entry| {
            use veyra_engine_api::ConsoleLevel;
            let (level, method) = match entry.level {
                ConsoleLevel::Log => ("info", "log"),
                ConsoleLevel::Info => ("info", "info"),
                ConsoleLevel::Warn => ("warn", "warn"),
                ConsoleLevel::Error => ("error", "error"),
                // M161: `console.debug` (BiDi `log.entryAdded`
                // level `"debug"`).
                ConsoleLevel::Debug => ("debug", "debug"),
            };
            BidiEvent::new(
                "log.entryAdded",
                json!({
                    "level": level,
                    "source": { "realm": realm, "context": context },
                    "text": entry.message,
                    "timestamp": epoch_ms(),
                    "type": "console",
                    "method": method,
                    "args": [{ "type": "string", "value": entry.message }],
                }),
            )
        })
        .collect()
}

/// M96: script errors a command produced -> `log.entryAdded`
/// events, the exception sibling of `console_to_log_events`.
/// `type: "javascript"`, `level: "error"`, `text` is the error
/// message. Same subscription gating as the console events.
/// NO `stackTrace`, NO `exceptionDetails` — Veyra has no stack
/// (the plan forbids faking one). Dedup is structural: the
/// actor's diff hands each error to exactly one command.
///
/// PLAN CORRECTION: the plan says `type: "exception"`, but the
/// BiDi spec has no such type — a log entry's `type` is
/// `"console"` or `"javascript"` only (MDN `log.entryAdded`;
/// an unhandled JS error is `"javascript"`). Puppeteer
/// 25.16.0 proves the point concretely:
/// `isJavaScriptLogEntry` is `type === 'javascript'`, and any
/// other type falls to the "Unhandled LogEntry" branch — a
/// `type: "exception"` event would NEVER surface as
/// `pageerror`. So the event is `"javascript"`; `pageerror`
/// firing in the gate script is itself proof of the type.
fn errors_to_log_events(
    state: &Arc<ServerState>,
    session: &Option<String>,
    target_id: u64,
    realm: &str,
    errors: &[JsError],
) -> Vec<BidiEvent> {
    if errors.is_empty() || !wants_event(state, session, "log.entryAdded") {
        return Vec::new();
    }
    let context = context_id(target_id);
    errors
        .iter()
        .map(|err| {
            BidiEvent::new(
                "log.entryAdded",
                json!({
                    "level": "error",
                    "source": { "realm": realm, "context": context },
                    "text": err.message,
                    "timestamp": epoch_ms(),
                    "type": "javascript",
                }),
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------
// browsingContext module
// ---------------------------------------------------------------------------

/// `browsingContext.create`: a new tab. `type` must be `"tab"`
/// Map an engine context error to the BiDi error code (M42):
/// an unknown context is the spec's `no such user context`;
/// any other engine failure is `unknown error` with the real
/// message (never a made-up code).
fn user_context_error(message: String) -> BidiError {
    if message.starts_with("no such browser context") {
        BidiError::new(
            crate::protocol::error_code::NO_SUCH_USER_CONTEXT,
            message,
        )
    } else {
        BidiError::new(crate::protocol::error_code::UNKNOWN_ERROR, message)
    }
}

fn engine_gone() -> BidiError {
    BidiError::new(
        crate::protocol::error_code::UNKNOWN_ERROR,
        "engine thread is gone",
    )
}

/// `browser.getUserContexts` (M42): the engine registry —
/// `"default"` first, then in creation order.
async fn browser_get_user_contexts(state: &Arc<ServerState>) -> Result<Value, BidiError> {
    match state.actor.list_browser_contexts().await {
        Some(ids) => Ok(json!({
            "userContexts": ids
                .iter()
                .map(|id| json!({ "userContext": id }))
                .collect::<Vec<_>>(),
        })),
        None => Err(engine_gone()),
    }
}

/// `browser.createUserContext` (M42): mint a context id
/// (`ctx-N`) in the engine. `proxy` is an honest `invalid
/// argument` when present and non-empty (no proxy support in
/// Veyra — Puppeteer sends `proxy` only when the user set a
/// proxy server; an absent or empty `proxy` is fine).
async fn veyra_set_rendering_mode(state: &Arc<ServerState>, params: &Value) -> Result<Value, BidiError> {
    let ctx = params.get("userContext").and_then(Value::as_str).unwrap_or("default").to_string();
    let mode_str = params.get("mode").and_then(Value::as_str).unwrap_or("");
    let mode = veyra_engine_api::RenderingMode::parse(mode_str)
        .map_err(BidiError::invalid_argument)?;
    match state.actor.set_rendering_mode(ctx, mode).await {
        Some(Ok(())) => Ok(json!({})),
        Some(Err(e)) => Err(BidiError::invalid_argument(e)),
        None => Err(engine_gone()),
    }
}

async fn browser_create_user_context(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    if let Some(proxy) = params.get("proxy") {
        match proxy.as_object() {
            Some(obj) if !obj.is_empty() => {
                return Err(BidiError::invalid_argument("proxy is not supported"));
            }
            Some(_) => {} // Empty proxy object: nothing to configure.
            None => {
                return Err(BidiError::invalid_argument("proxy must be an object"));
            }
        }
    }
    // M273: opt-in extension param; unknown = invalid argument.
    let mode = match params.get("veyraRenderingMode") {
        None => veyra_engine_api::RenderingMode::Normal,
        Some(Value::String(m)) => match veyra_engine_api::RenderingMode::parse(m) {
            Ok(mode) => mode,
            Err(e) => return Err(BidiError::invalid_argument(e)),
        },
        Some(_) => return Err(BidiError::invalid_argument("veyraRenderingMode must be a string")),
    };
    match state.actor.create_browser_context_with_mode(mode).await {
        Some(id) => Ok(json!({ "userContext": id })),
        None => Err(engine_gone()),
    }
}

/// `browser.removeUserContext` (M42): dispose the context.
/// An unknown id is the spec's `no such user context`; the
/// default context cannot be removed (`invalid argument`).
async fn browser_remove_user_context(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let user_context = params
        .get("userContext")
        .and_then(|u| u.as_str())
        .ok_or_else(|| BidiError::invalid_argument("missing params.userContext"))?;
    if user_context == "default" {
        return Err(BidiError::invalid_argument(
            "the default user context cannot be removed",
        ));
    }
    match state
        .actor
        .dispose_browser_context(user_context.to_string())
        .await
    {
        Some(Ok(_closed)) => Ok(json!({})),
        Some(Err(message)) => Err(user_context_error(message)),
        None => Err(engine_gone()),
    }
}

/// The `partition` of a `storage.*` call (M42), resolved to a
/// user context id:
/// * absent → `"default"` (lenient: the spec requires it, but a
///   missing partition can only mean the default context);
/// * `{type: "storageKey", userContext, sourceOrigin?}` — the
///   shape Puppeteer's `UserContext` sends. `sourceOrigin`
///   present → `unsupported operation` (no per-origin
///   partitioning in Veyra — one jar per context);
/// * `{type: "context", context}` — the shape Puppeteer's
///   `BrowsingContext.getCookies` / `setCookie` send
///   (`page.cookies()`): the browsing context's own user
///   context, resolved through the actor. (An addition beyond
///   the M42 plan's `storageKey`-only contract, recorded in
///   CONTEXT_ISOLATION_EVALUATION.md.)
/// Any other type → `invalid argument`.
async fn storage_partition(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<String, BidiError> {
    let Some(partition) = params.get("partition").and_then(Value::as_object) else {
        return Ok("default".to_string());
    };
    match partition.get("type").and_then(Value::as_str) {
        Some("storageKey") => {
            if partition.get("sourceOrigin").is_some() {
                return Err(BidiError::new(
                    crate::protocol::error_code::UNSUPPORTED_OPERATION,
                    "sourceOrigin partitions are not supported",
                ));
            }
            Ok(partition
                .get("userContext")
                .and_then(Value::as_str)
                .unwrap_or("default")
                .to_string())
        }
        Some("context") => {
            let context = partition
                .get("context")
                .and_then(Value::as_str)
                .ok_or_else(|| BidiError::invalid_argument("partition.context is required"))?;
            let target_id: u64 = context.parse().map_err(|_| {
                BidiError::new(
                    crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
                    format!("no such browsing context: {context}"),
                )
            })?;
            match state.actor.get_target(target_id).await {
                Some(Some(info)) => Ok(info
                    .browser_context_id
                    .unwrap_or_else(|| "default".to_string())),
                Some(None) => Err(BidiError::new(
                    crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
                    format!("no such browsing context: {context}"),
                )),
                None => Err(engine_gone()),
            }
        }
        Some(other) => Err(BidiError::invalid_argument(format!(
            "partition type {other:?} is not supported"
        ))),
        None => Err(BidiError::invalid_argument(
            "partition.type is required",
        )),
    }
}

/// Serialize one stored cookie as a BiDi `storage.Cookie`
/// (M42). The shape is what Puppeteer 25.16.0's
/// `bidiToPuppeteerCookie` reads: `value` is a `BytesValue`
/// (`{type: "string", value}` — a plain string would make the
/// mapped Puppeteer cookie `undefined`); `sameSite` is
/// lowercase (`strict` / `lax` / `none`); `expiry` is OMITTED
/// for session cookies (`expiry ?? -1` on the Puppeteer side);
/// the domain carries NO leading dot (that is a CDP/Playwright
/// convention, not a BiDi one).
fn bidi_cookie_json(view: &CookieView) -> Value {
    let mut obj = json!({
        "name": view.name,
        "value": { "type": "string", "value": view.value },
        "domain": view.domain.clone().unwrap_or_default(),
        "path": view.path,
        "size": view.name.len() + view.value.len(),
        "httpOnly": view.http_only,
        "secure": view.secure,
        "sameSite": match view.same_site.as_deref() {
            Some(s) if s.eq_ignore_ascii_case("strict") => "strict",
            Some(s) if s.eq_ignore_ascii_case("none") => "none",
            _ => "lax",
        },
    });
    if let Some(expires) = view.expires {
        if let Ok(d) = expires.duration_since(UNIX_EPOCH) {
            obj["expiry"] = json!(d.as_secs());
        }
    }
    obj
}

/// `storage.getCookies` (M42): the partition's cookies.
async fn storage_get_cookies(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let context = storage_partition(state, params).await?;
    match state.actor.get_cookies(context).await {
        Some(Ok(cookies)) => Ok(json!({
            "cookies": cookies.iter().map(bidi_cookie_json).collect::<Vec<_>>(),
        })),
        Some(Err(message)) => Err(user_context_error(message)),
        None => Err(engine_gone()),
    }
}

/// Validate a BiDi `storage.PartialCookie` into a jar input
/// (M42). Unlike CDP, BiDi has no `url`: `domain` is required
/// (a `goog:url` without a domain is `invalid argument` — the
/// plan's contract; Puppeteer sends `domain` for the normal
/// `setCookie` path). `value` is a `BytesValue`
/// (`{type: "string"|"base64", value}`) — a plain string is
/// also accepted (lenient read). `expiry` absent = session
/// cookie; `0` = delete (the jar honours it). `sameSite`
/// `default` (what Puppeteer sends when the user did not set
/// one) means "no SameSite". `partitionKey` is an honest
/// error (no partitioned cookies in Veyra).
fn parse_bidi_partial_cookie(
    cookie: &serde_json::Map<String, Value>,
) -> Result<CookieInput, BidiError> {
    let name = cookie
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| BidiError::invalid_argument("cookie name is required"))?;
    if name.is_empty() {
        return Err(BidiError::invalid_argument(
            "cookie name must not be empty",
        ));
    }
    let value = match cookie.get("value") {
        Some(Value::String(s)) => s.clone(),
        Some(v) => {
            let vtype = v.get("type").and_then(Value::as_str).unwrap_or("");
            let raw = v.get("value").and_then(Value::as_str).unwrap_or("");
            match vtype {
                "string" => raw.to_string(),
                "base64" => String::from_utf8_lossy(
                    &veyra_engine_api::decode_base64(raw).unwrap_or_default(),
                )
                .into_owned(),
                _ => {
                    return Err(BidiError::invalid_argument(
                        "cookie value.type must be string or base64",
                    ));
                }
            }
        }
        None => {
            return Err(BidiError::invalid_argument(
                "cookie value is required",
            ));
        }
    };
    if cookie.contains_key("partitionKey") || cookie.contains_key("goog:partitionKey") {
        return Err(BidiError::invalid_argument(
            "partitionKey is not supported",
        ));
    }
    // `domain` is optional in the BiDi spec (`PartialCookie`):
    // Puppeteer's `BrowserContext.setCookie({url, ...})` sends
    // NO domain but a Chrome extension property `goog:url`
    // (via `cdpSpecificCookiePropertiesFromPuppeteerToBidi`),
    // and Chrome derives the cookie's host from that URL.
    // Mirror the CDP `parse_cdp_set_cookies` rule (§3.7
    // correction): url present → domain = url host, host-only,
    // path = default-path of the url, secure = (https);
    // explicit domain → domain cookie, path/secure from the
    // fields. Neither domain nor goog:url is still an error.
    let (domain, host_only, path, secure) = match (
        cookie.get("domain").and_then(Value::as_str),
        cookie.get("goog:url").and_then(Value::as_str),
    ) {
        (Some(domain), _) => {
            let domain = domain.trim_start_matches('.').to_ascii_lowercase();
            if domain.is_empty() {
                return Err(BidiError::invalid_argument(
                    "cookie domain must not be empty",
                ));
            }
            let path = cookie
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or("/")
                .to_string();
            let secure = cookie
                .get("secure")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            (domain, false, path, secure)
        }
        (None, Some(url)) => {
            let parsed = veyra_core::parse_url(url).map_err(|_| {
                BidiError::invalid_argument(format!(
                    "cookie goog:url is not a valid URL: {url}"
                ))
            })?;
            if matches!(parsed.scheme.as_str(), "about" | "data") {
                return Err(BidiError::invalid_argument(format!(
                    "cookie goog:url scheme is not supported: {}",
                    parsed.scheme
                )));
            }
            let host = parsed.host.to_ascii_lowercase();
            let path = match cookie.get("path").and_then(Value::as_str) {
                Some(p) => p.to_string(),
                None => veyra_engine_api::default_cookie_path(&parsed.path),
            };
            let secure = match cookie.get("secure").and_then(Value::as_bool) {
                Some(s) => s,
                None => parsed.scheme == "https",
            };
            (host, true, path, secure)
        }
        (None, None) => {
            return Err(BidiError::invalid_argument("cookie domain is required"));
        }
    };
    let same_site = match cookie.get("sameSite").and_then(Value::as_str) {
        None | Some("default") => None,
        Some(s) if s.eq_ignore_ascii_case("strict") => Some("Strict".to_string()),
        Some(s) if s.eq_ignore_ascii_case("lax") => Some("Lax".to_string()),
        Some(s) if s.eq_ignore_ascii_case("none") => Some("None".to_string()),
        Some(_) => {
            return Err(BidiError::invalid_argument(
                "sameSite must be strict, lax, none or default",
            ));
        }
    };
    let expires = match cookie.get("expiry").and_then(Value::as_u64) {
        None => None,
        Some(0) => Some(UNIX_EPOCH),
        Some(e) => Some(UNIX_EPOCH + std::time::Duration::from_secs(e)),
    };
    Ok(CookieInput {
        name: name.to_string(),
        value,
        domain: Some(domain),
        host_only,
        path,
        expires,
        secure,
        http_only: cookie
            .get("httpOnly")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        same_site,
    })
}

/// `storage.setCookie` (M42): insert one cookie into the
/// partition's jar. The reply is `{}` (the spec has no result
/// fields).
async fn storage_set_cookie(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let context = storage_partition(state, params).await?;
    let cookie = params
        .get("cookie")
        .and_then(Value::as_object)
        .ok_or_else(|| BidiError::invalid_argument("missing params.cookie"))?;
    let input = parse_bidi_partial_cookie(cookie)?;
    match state.actor.set_cookies(context, vec![input]).await {
        Some(Ok(())) => Ok(json!({})),
        Some(Err(message)) => Err(user_context_error(message)),
        None => Err(engine_gone()),
    }
}

/// `storage.deleteCookies` (M42): delete the partition's
/// cookies matching the optional `filter` (`name` / `domain` /
/// `path` when given — `value` is ignored: a filter value
/// would require the jar to compare secrets it should not
/// need). No filter → clear the whole jar. The reply is `{}`.
async fn storage_delete_cookies(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let context = storage_partition(state, params).await?;
    let (name, domain, path) = match params.get("filter").and_then(Value::as_object) {
        None => (None, None, None),
        Some(f) => (
            f.get("name").and_then(Value::as_str).map(str::to_string),
            f.get("domain").and_then(Value::as_str).map(str::to_string),
            f.get("path").and_then(Value::as_str).map(str::to_string),
        ),
    };
    match state
        .actor
        .delete_cookies(context, name, domain, path)
        .await
    {
        Some(Ok(())) => Ok(json!({})),
        Some(Err(message)) => Err(user_context_error(message)),
        None => Err(engine_gone()),
    }
}

/// (Veyra has no windows); `userContext` is passed through to
/// the engine (M42) — an unknown id errors with the spec's `no
/// such user context` (the old code answered the WRONG code,
/// `no such browsing context`, for a context problem).
/// `referenceContext` is `unsupported operation` (no opener
/// tracking). The `contextCreated` / `realmCreated` events come
/// from the broadcast channel (the actor emits
/// `TargetEvent::Created` during the call) — NOT from here, so
/// they can never overtake this response.
async fn browsing_context_create(
    state: &Arc<ServerState>,
    session: &Option<String>,
    params: &Value,
) -> Result<Value, BidiError> {
    let kind = params
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or("tab");
    if kind != "tab" {
        return Err(BidiError::new(
            crate::protocol::error_code::UNSUPPORTED_OPERATION,
            format!("browsingContext.create type {kind:?} is not supported (Veyra has tabs only)"),
        ));
    }
    let user_context = params
        .get("userContext")
        .and_then(|u| u.as_str())
        .map(str::to_string);
    if params.get("referenceContext").is_some() {
        return Err(BidiError::new(
            crate::protocol::error_code::UNSUPPORTED_OPERATION,
            "referenceContext (opener) is not supported",
        ));
    }
    let background = params.get("background").and_then(|b| b.as_bool()).unwrap_or(false);
    match state
        .actor
        .create_target(None, user_context, background)
        .await
    {
        Some(Ok(info)) => {
            // M202 H14: the creating session owns the tab for
            // session-scoped preload (contexts=None).
            if let (Some(session_id), Ok(tab_id)) =
                (session.as_ref(), info.target_id.parse::<u64>())
            {
                let _ = state
                    .actor
                    .claim_tab_for_session(tab_id, session_id.clone())
                    .await;
            }
            Ok(json!({
            "context": info.target_id,
            // M155: W3C BiDi §7.3.3.4 step 13 always sets it.
            "userContext": info.browser_context_id.as_deref().unwrap_or("default"),
            }))
        }
        Some(Err(message)) => Err(BidiError::new(
            crate::protocol::error_code::NO_SUCH_USER_CONTEXT,
            message,
        )),
        None => Err(BidiError::new(
            crate::protocol::error_code::UNKNOWN_ERROR,
            "engine thread is gone",
        )),
    }
}

/// `browsingContext.navigate`: load `url` in `context`.
/// M208 A200-M19: `wait` is honoured — `none` spawns the
/// navigation and returns immediately (`navigation: null`,
/// the spec shape when no id is available yet; lifecycle
/// events arrive via broadcast), a newer navigate aborts a
/// still-pending one for the same context; `interactive` /
/// `complete` await the load (the engine load is one
/// synchronous commit, so both conditions are met on return;
/// `interactive` may return after `complete`, never before
/// DOMContentLoaded). The `load` / `domContentLoaded` events
/// come from the broadcast channel AFTER this response (M21
/// ordering) on the awaited path. `navigation` is the loader
/// id the engine minted for this load (real, unique).
async fn browsing_context_navigate(
    state: &Arc<ServerState>,
    session: &Option<String>,
    params: &Value,
) -> (Result<Value, BidiError>, Vec<BidiEvent>) {
    let target_id = match parse_context(params) {
        Ok(id) => id,
        Err(e) => return (Err(e), Vec::new()),
    };
    if let Some(wait) = params.get("wait").and_then(|w| w.as_str()) {
        if !matches!(wait, "none" | "interactive" | "complete") {
            return (
                Err(BidiError::invalid_argument(format!(
                    "wait must be none, interactive or complete, not {wait:?}"
                ))),
                Vec::new(),
            );
        }
    }
    let wait_none = params.get("wait").and_then(|w| w.as_str()) == Some("none");
    let url = match params.get("url").and_then(|u| u.as_str()) {
        Some(u) => u.to_string(),
        None => {
            return (
                Err(BidiError::invalid_argument("missing params.url")),
                Vec::new(),
            )
        }
    };
    // M179: a child-frame context navigates the frame.
    if is_frame_id(target_id) {
        if wait_none {
            let actor = state.actor.clone();
            let url2 = url.clone();
            let handle = tokio::spawn(async move {
                let _ = actor.navigate_frame(target_id, url2).await;
            });
            if let Some(prev) = state
                .pending_navigations
                .lock()
                .unwrap()
                .insert(target_id, handle.abort_handle())
            {
                prev.abort();
            }
            return (Ok(json!({ "navigation": null, "url": url })), Vec::new());
        }
        return match state.actor.navigate_frame(target_id, url).await {
            Some(Ok(info)) => (
                Ok(json!({ "navigation": null, "url": info.url })),
                Vec::new(),
            ),
            Some(Err(message)) => (
                Err(BidiError::new(
                    crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
                    message,
                )),
                Vec::new(),
            ),
            None => (
                Err(BidiError::new(
                    crate::protocol::error_code::UNKNOWN_ERROR,
                    "engine thread is gone",
                )),
                Vec::new(),
            ),
        };
    }
    if state.actor.get_target(target_id).await.is_none() {
        return (
            Err(BidiError::new(
                crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
                format!("no such browsing context: {target_id}"),
            )),
            Vec::new(),
        );
    }
    if wait_none {
        let actor = state.actor.clone();
        let url2 = url.clone();
        let handle = tokio::spawn(async move {
            let _ = actor.navigate(target_id, url2).await;
        });
        if let Some(prev) = state
            .pending_navigations
            .lock()
            .unwrap()
            .insert(target_id, handle.abort_handle())
        {
            prev.abort();
        }
        return (Ok(json!({ "navigation": null, "url": url })), Vec::new());
    }
    let outcome = match state.actor.navigate(target_id, url).await {
        Some(Ok(reply)) => reply,
        Some(Err(message)) => {
            return (
                Err(BidiError::new(
                    crate::protocol::error_code::UNKNOWN_ERROR,
                    message,
                )),
                Vec::new(),
            )
        }
        None => {
            return (
                Err(BidiError::new(
                    crate::protocol::error_code::UNKNOWN_ERROR,
                    "engine thread is gone",
                )),
                Vec::new(),
            )
        }
    };
    let mut events = console_to_log_events(state, session, target_id, &current_realm_id(state, target_id), &outcome.console_new);
    // M96: console first, then the exception events.
    events.extend(errors_to_log_events(state, session, target_id, &current_realm_id(state, target_id), &outcome.script_errors_new));
    (
        Ok(json!({ "navigation": outcome.loader_id, "url": outcome.url })),
        events,
    )
}

/// `browsingContext.traverseHistory` (M57): move `delta`
/// entries in the context's navigation history (`delta` −1 =
/// back, +1 = forward, 0 = reload — the Puppeteer
/// `page.goBack()` / `page.goForward()` path). Returns `{}` on
/// success. Errors (all `invalid argument`, mirroring the CDP
/// `navigateToHistoryEntry` unknown-id → −32602): missing /
/// non-integer `delta`; unknown context (`no such browsing
/// context`); a `delta` that lands outside the history. The
/// traversal runs the full load (same engine path as the CDP
/// history entry), so `popstate` fires on the page with the
/// target entry's state before the reply.
async fn browsing_context_traverse_history(
    state: &Arc<ServerState>,
    session: &Option<String>,
    params: &Value,
) -> (Result<Value, BidiError>, Vec<BidiEvent>) {
    let target_id = match parse_context(params) {
        Ok(id) => id,
        Err(e) => return (Err(e), Vec::new()),
    };
    let delta = match params.get("delta").and_then(|d| d.as_i64()) {
        Some(d) => d,
        None => {
            return (
                Err(BidiError::invalid_argument(
                    "missing or non-integer params.delta",
                )),
                Vec::new(),
            )
        }
    };
    if state.actor.get_target(target_id).await.is_none() {
        return (
            Err(BidiError::new(
                crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
                format!("no such browsing context: {target_id}"),
            )),
            Vec::new(),
        );
    }
    if delta == 0 {
        let outcome = match state.actor.reload(target_id).await {
            Some(Ok(reply)) => reply,
            Some(Err(message)) => {
                return (
                    Err(BidiError::new(
                        crate::protocol::error_code::UNKNOWN_ERROR,
                        message,
                    )),
                    Vec::new(),
                )
            }
            None => {
                return (
                    Err(BidiError::new(
                        crate::protocol::error_code::UNKNOWN_ERROR,
                        "engine thread is gone",
                    )),
                    Vec::new(),
                )
            }
        };
        let mut events = console_to_log_events(state, session, target_id, &current_realm_id(state, target_id), &outcome.console_new);
        // M96: console first, then the exception events.
        events.extend(errors_to_log_events(state, session, target_id, &current_realm_id(state, target_id), &outcome.script_errors_new));
        return (Ok(json!({})), events);
    }
    let (current_index, entries) = match state.actor.navigation_history(target_id).await {
        Some(Some(history)) => history,
        _ => {
            return (
                Err(BidiError::new(
                    crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
                    format!("no such browsing context: {target_id}"),
                )),
                Vec::new(),
            )
        }
    };
    let target = current_index as i64 + delta;
    if target < 0 || target as usize >= entries.len() {
        return (
            Err(BidiError::invalid_argument(format!(
                "history delta {delta} out of range (current index {current_index}, {} entries)",
                entries.len()
            ))),
            Vec::new(),
        );
    }
    let outcome = match state
        .actor
        .navigate_to_history_entry(target_id, target as u64)
        .await
    {
        Some(Ok(reply)) => reply,
        Some(Err(message)) => {
            return (
                Err(BidiError::new(
                    crate::protocol::error_code::UNKNOWN_ERROR,
                    message,
                )),
                Vec::new(),
            )
        }
        None => {
            return (
                Err(BidiError::new(
                    crate::protocol::error_code::UNKNOWN_ERROR,
                    "engine thread is gone",
                )),
                Vec::new(),
            )
        }
    };
    let mut events = console_to_log_events(state, session, target_id, &current_realm_id(state, target_id), &outcome.console_new);
    // M96: console first, then the exception events.
    events.extend(errors_to_log_events(state, session, target_id, &current_realm_id(state, target_id), &outcome.script_errors_new));
    (Ok(json!({})), events)
}

/// `browsingContext.getTree`: the live context tree — one
/// root context per engine tab (M179: child frames nested in
/// `children`, recursively). Context id = tab id as a string
/// for roots, frame id as a string for children. `root` is
/// honored (a tab or a frame; unknown → `no such browsing
/// context`); `maxDepth` bounds the children nesting (0 = the
/// root alone). Worker targets are not browsing contexts and
/// never appear.
async fn browsing_context_get_tree(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let Some(targets) = state.actor.list_targets().await else {
        return Err(BidiError::new(
            crate::protocol::error_code::UNKNOWN_ERROR,
            "engine thread is gone",
        ));
    };
    let max_depth = params.get("maxDepth").and_then(|d| d.as_u64());
    let root = params.get("root").and_then(|r| r.as_str());
    let mut contexts: Vec<Value> = Vec::new();
    for info in targets.iter().filter(|t| t.kind == "page") {
        let tab_id: u64 = info.target_id.parse().unwrap_or(0);
        let frames = state.actor.get_frames(tab_id).await.unwrap_or_default();
        let user_context = info.browser_context_id.as_deref().unwrap_or("default");
        match root {
            None => {
                let mut value = context_info(info);
                value["children"] = json!(match max_depth {
                    Some(0) => Vec::new(),
                    _ => frames
                        .iter()
                        .filter(|f| f.parent_frame_id == 0)
                        .map(|f| {
                            frame_context_info(
                                f,
                                &frames,
                                user_context,
                                max_depth.map(|d| d - 1),
                            )
                        })
                        .collect::<Vec<Value>>(),
                });
                contexts.push(value);
            }
            Some(want) if want == info.target_id => {
                let mut value = context_info(info);
                value["children"] = json!(match max_depth {
                    Some(0) => Vec::new(),
                    _ => frames
                        .iter()
                        .filter(|f| f.parent_frame_id == 0)
                        .map(|f| {
                            frame_context_info(
                                f,
                                &frames,
                                user_context,
                                max_depth.map(|d| d - 1),
                            )
                        })
                        .collect::<Vec<Value>>(),
                });
                contexts.push(value);
            }
            Some(want) => {
                if let Some(frame) = frames.iter().find(|f| f.frame_id.to_string() == want) {
                    contexts.push(frame_context_info(
                        frame,
                        &frames,
                        user_context,
                        max_depth,
                    ));
                }
            }
        }
    }
    if root.is_some() && contexts.is_empty() {
        return Err(BidiError::new(
            crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
            format!("no such browsing context: {:?}", root.unwrap_or("")),
        ));
    }
    Ok(json!({ "contexts": contexts }))
}

/// `browsingContext.close`: close the tab. `promptUnload` is
/// accepted and ignored (no `beforeunload` support — recorded
/// in the evaluation). The `contextDestroyed` / `realmDestroyed`
/// events come from the broadcast channel, after this response.
async fn browsing_context_close(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let target_id = parse_context(params)?;
    match state.actor.close_target(target_id).await {
        Some(true) => Ok(json!({})),
        _ => Err(BidiError::new(
            crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
            format!("no such browsing context: {target_id}"),
        )),
    }
}

/// `browsingContext.captureScreenshot`: PNG only, viewport only.
/// `jpeg` → `unsupported operation` (never a silent PNG);
/// `clip` → `unsupported operation`; `origin: "document"` →
/// `unsupported operation` (no full-document capture).
/// Returns base64 PNG (`"data"`).
async fn browsing_context_capture_screenshot(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let target_id = parse_context(params)?;
    if let Some(format) = params.get("format").and_then(|f| f.get("type")).and_then(|t| t.as_str())
    {
        if format != "image/png" {
            return Err(BidiError::new(
                crate::protocol::error_code::UNSUPPORTED_OPERATION,
                format!("screenshot format {format:?} is not supported (PNG only)"),
            ));
        }
    }
    if params.get("clip").is_some() {
        return Err(BidiError::new(
            crate::protocol::error_code::UNSUPPORTED_OPERATION,
            "screenshot clip is not supported",
        ));
    }
    if let Some(origin) = params.get("origin").and_then(|o| o.as_str()) {
        if origin != "viewport" {
            return Err(BidiError::new(
                crate::protocol::error_code::UNSUPPORTED_OPERATION,
                format!("screenshot origin {origin:?} is not supported (viewport only)"),
            ));
        }
    }
    match state.actor.screenshot(target_id, None).await {
        Some(Ok(Some(png))) => Ok(json!({ "data": encode_base64(&png) })),
        Some(Ok(None)) => Err(BidiError::new(
            crate::protocol::error_code::UNABLE_TO_CAPTURE_SCREEN,
            "rasterization is unavailable in this build",
        )),
        Some(Err(message)) => Err(BidiError::new(
            crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
            message,
        )),
        None => Err(BidiError::new(
            crate::protocol::error_code::UNKNOWN_ERROR,
            "engine thread is gone",
        )),
    }
}

/// `browsingContext.print` (M271): one-page PDF of the
/// composited viewport raster. Page/margin in cm, scale
/// 0.1..=2 (spec range); orientation swaps page dims.
/// Returns base64 PDF (`"data"`). Background/shrinkToFit
/// accepted: the raster always includes background and
/// always fits the page (recorded remainder: no text-layer
/// PDF, no multi-page flow).
async fn browsing_context_print(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let target_id = parse_context(params)?;
    let num = |v: Option<&Value>, what: &str| -> Result<Option<f64>, BidiError> {
        match v {
            None => Ok(None),
            Some(v) => v.as_f64().map(Some).ok_or_else(|| {
                BidiError::invalid_argument(format!("print {what} must be a number"))
            }),
        }
    };
    let scale = num(params.get("scale"), "scale")?.unwrap_or(1.0);
    if !(0.1..=2.0).contains(&scale) {
        return Err(BidiError::invalid_argument(
            "print scale must be between 0.1 and 2",
        ));
    }
    let page = params.get("page");
    let mut page_w = num(page.and_then(|p| p.get("width")), "page.width")?.unwrap_or(21.59);
    let mut page_h = num(page.and_then(|p| p.get("height")), "page.height")?.unwrap_or(27.94);
    if page_w <= 0.0 || page_h <= 0.0 {
        return Err(BidiError::invalid_argument(
            "print page width/height must be positive",
        ));
    }
    match params.get("orientation").and_then(|o| o.as_str()) {
        None | Some("portrait") => {}
        Some("landscape") => std::mem::swap(&mut page_w, &mut page_h),
        Some(other) => {
            return Err(BidiError::invalid_argument(format!(
                "print orientation must be portrait or landscape, got {other:?}"
            )))
        }
    }
    let margin = params.get("margin");
    let m = |k: &str| num(margin.and_then(|p| p.get(k)), "margin");
    let margins = [m("top")?, m("bottom")?, m("left")?, m("right")?];
    if margins.iter().flatten().any(|v| *v < 0.0) {
        return Err(BidiError::invalid_argument(
            "print margins must not be negative",
        ));
    }
    let margin_cm = margins.iter().flatten().copied().fold(1.0f64, f64::max);
    match state
        .actor
        .print_pdf(target_id, page_w, page_h, margin_cm, scale)
        .await
    {
        Some(Ok(Some(pdf))) => Ok(json!({ "data": encode_base64(&pdf) })),
        Some(Ok(None)) => Err(BidiError::new(
            crate::protocol::error_code::UNSUPPORTED_OPERATION,
            "print rasterization is unavailable in this build",
        )),
        Some(Err(message)) => Err(BidiError::new(
            crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
            message,
        )),
        None => Err(BidiError::new(
            crate::protocol::error_code::UNKNOWN_ERROR,
            "engine thread is gone",
        )),
    }
}

/// `browsingContext.setBypassCSP` (M271): `{context, bypass}`
/// — bypass is a bool or null (null = default/off). Per-tab;
/// applies to the next document load and to subresource
/// checks immediately; dies with the tab.
async fn browsing_context_set_bypass_csp(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let target_id = parse_context(params)?;
    let bypass = match params.get("bypass") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(BidiError::invalid_argument(
                "setBypassCSP bypass must be a boolean or null",
            ))
        }
    };
    match state.actor.set_bypass_csp(target_id, bypass).await {
        Some(()) => Ok(json!({})),
        None => Err(BidiError::new(
            crate::protocol::error_code::UNKNOWN_ERROR,
            "engine thread is gone",
        )),
    }
}

/// Base64 (standard alphabet, padded) — hand-rolled, no new
/// dependency (same as M21's `encode_base64`).
fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(n >> 18 & 63) as usize] as char);
        out.push(TABLE[(n >> 12 & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6 & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// `browsingContext.reload`: re-load the tab's current URL
/// (same result shape as navigate). `ignoreCache` is accepted;
/// the engine re-runs the load either way (recorded in the
/// evaluation).
async fn browsing_context_reload(
    state: &Arc<ServerState>,
    session: &Option<String>,
    params: &Value,
) -> (Result<Value, BidiError>, Vec<BidiEvent>) {
    let target_id = match parse_context(params) {
        Ok(id) => id,
        Err(e) => return (Err(e), Vec::new()),
    };
    let outcome = match state.actor.reload(target_id).await {
        Some(Ok(reply)) => reply,
        Some(Err(message)) => {
            return (
                Err(BidiError::new(
                    crate::protocol::error_code::UNKNOWN_ERROR,
                    message,
                )),
                Vec::new(),
            )
        }
        None => {
            return (
                Err(BidiError::new(
                    crate::protocol::error_code::UNKNOWN_ERROR,
                    "engine thread is gone",
                )),
                Vec::new(),
            )
        }
    };
    let mut events = console_to_log_events(state, session, target_id, &current_realm_id(state, target_id), &outcome.console_new);
    // M96: console first, then the exception events.
    events.extend(errors_to_log_events(state, session, target_id, &current_realm_id(state, target_id), &outcome.script_errors_new));
    (
        Ok(json!({ "navigation": outcome.loader_id, "url": outcome.url })),
        events,
    )
}

/// `browsingContext.activate`: bring the tab to the front.
async fn browsing_context_activate(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let target_id = parse_context(params)?;
    match state.actor.bring_to_front(target_id).await {
        Some(true) => Ok(json!({})),
        _ => Err(BidiError::new(
            crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
            format!("no such browsing context: {target_id}"),
        )),
    }
}

/// M215: `browsingContext.setViewport` — viewport size +
/// devicePixelRatio (null viewport resets to 800x600 @1).
async fn browsing_context_set_viewport(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let _target_id = parse_context(params)?;
    let (w, h) = match params.get("viewport") {
        Some(v) if !v.is_null() => (
            v.get("width").and_then(Value::as_f64).unwrap_or(800.0) as f32,
            v.get("height").and_then(Value::as_f64).unwrap_or(600.0) as f32,
        ),
        _ => (800.0, 600.0),
    };
    let dpr = params.get("devicePixelRatio").and_then(Value::as_f64).unwrap_or(1.0);
    if !(dpr > 0.0) {
        return Err(BidiError::new(
            crate::protocol::error_code::INVALID_ARGUMENT,
            "devicePixelRatio must be positive".to_string(),
        ));
    }
    let _ = state.actor.set_device_pixel_ratio(dpr as f32).await;
    match state.actor.resize(w, h).await {
        Some(()) => Ok(json!({})),
        None => Err(BidiError::new(
            crate::protocol::error_code::UNKNOWN_ERROR,
            "engine shutting down".to_string(),
        )),
    }
}

// ---------------------------------------------------------------------------
// script module
// ---------------------------------------------------------------------------

/// `resultOwnership` for evaluate/callFunction: `"root"`
/// (default) keeps a handle on object results; `"none"` returns
/// objects without one. Anything else is `invalid argument`.
fn parse_result_ownership(params: &Value) -> Result<bool, BidiError> {
    match params
        .get("resultOwnership")
        .and_then(|r| r.as_str())
        .unwrap_or("root")
    {
        "root" => Ok(true),
        "none" => Ok(false),
        other => Err(BidiError::invalid_argument(format!(
            "resultOwnership must be root or none, not {other:?}"
        ))),
    }
}

/// `serializationOptions` (M23): the real BiDi shape is
/// `{maxObjectDepth, maxDomDepth, includeShadowTree}` — M22 only
/// recognized an invented `serialization` field (`"idOnly"`),
/// which is kept for compatibility. Returns the client's
/// `maxObjectDepth` (`None` = absent = unbounded per spec; the
/// runtime caps the effective depth at 512 and the node count at
/// 100k). `maxDomDepth` and `includeShadowTree` are accepted and
/// ignored: Veyra never serializes DOM nodes inline (they stay
/// handles), so there is nothing for those options to limit.
fn parse_serialization_options(params: &Value) -> Result<Option<u32>, BidiError> {
    let Some(options) = params.get("serializationOptions") else {
        return Ok(None);
    };
    let options = match options.as_object() {
        Some(o) => o,
        None => {
            return Err(BidiError::invalid_argument(
                "serializationOptions must be an object",
            ));
        }
    };
    if let Some(serialization) = options.get("serialization").and_then(|s| s.as_str()) {
        if serialization != "idOnly" {
            return Err(BidiError::new(
                crate::protocol::error_code::UNSUPPORTED_OPERATION,
                format!(
                    "serialization {serialization:?} is not a supported serializationOptions value (only maxObjectDepth / maxDomDepth / includeShadowTree are)"
                ),
            ));
        }
    }
    match options.get("maxObjectDepth") {
        None => Ok(None),
        Some(v) => match v.as_u64() {
            Some(n) if n <= u32::MAX as u64 => Ok(Some(n as u32)),
            _ => Err(BidiError::invalid_argument(
                "maxObjectDepth must be a non-negative integer",
            )),
        },
    }
}

/// `script.evaluate`: run `expression` in the target's realm.
/// The result is `{"type": "success", "result": RemoteValue}`
/// or `{"type": "exception", "exceptionDetails"}` — both are
/// SUCCESS responses. Console entries the evaluation produced
/// come back as `log.entryAdded` events (gated by subscription).
async fn script_evaluate(
    state: &Arc<ServerState>,
    session: &Option<String>,
    params: &Value,
) -> (Result<Value, BidiError>, Vec<BidiEvent>) {
    let target_id = match parse_script_target(state, params) {
        Ok(id) => id,
        Err(e) => return (Err(e), Vec::new()),
    };
    // M111: the sandbox name comes from `{context, sandbox}`
    // or from a `{realm: "realm-<tab>-<n>"}` target (see
    // `target_sandbox_name`). A non-string `sandbox` is
    // `invalid argument`; an empty string means the default
    // realm (no sandbox). The registration itself happens after
    // `require_target`, below.
    let sandbox_name = match target_sandbox_name(state, params) {
        Ok(name) => name,
        Err(e) => return (Err(e), Vec::new()),
    };
    // M120: a `{realm: "realm-worker-<n>"}` target runs in a
    // worker realm (owning tab + engine worker id); anything
    // else is a window/sandbox target.
    let worker = match target_worker(state, params) {
        Ok(w) => w,
        Err(e) => return (Err(e), Vec::new()),
    };
    // M179: a child-frame context/realm target.
    let frame = target_frame(state, params).await;
    let expression = match params.get("expression").and_then(|e| e.as_str()) {
        Some(e) => e.to_string(),
        None => return (Err(BidiError::invalid_argument("missing params.expression")), Vec::new()),
    };
    let ownership_root = match parse_result_ownership(params) {
        Ok(b) => b,
        Err(e) => return (Err(e), Vec::new()),
    };
    let max_depth = match parse_serialization_options(params) {
        Ok(d) => d,
        Err(e) => return (Err(e), Vec::new()),
    };
    let await_promise = params
        .get("awaitPromise")
        .and_then(|a| a.as_bool())
        .unwrap_or(false);
    let info = match require_target(
        state,
        frame.map(|(_, tab_id)| tab_id).unwrap_or(target_id),
    )
    .await
    {
        Ok(info) => info,
        Err(_) => {
            return (
                Err(BidiError::new(
                    crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
                    format!("no such browsing context: {target_id}"),
                )),
                Vec::new(),
            );
        }
    };
    // M107: learn the sandbox — on first sight of the
    // `(context, sandbox)` pair the realmCreated event rides
    // with the response events, ahead of the console/exception
    // events (the realm is created before the script runs).
    let mut events = Vec::new();
    if let Some(sandbox) = &sandbox_name {
        if let Some(ev) = learn_sandbox_event(state, session, &info, sandbox) {
            events.push(ev);
        }
    }
    let outcome = match (worker, frame) {
        // M120: the worker evaluate — no sandbox, no
        // navigation hooks (a worker cannot navigate).
        (Some((tab_id, worker_id)), _) => state
            .actor
            .evaluate_worker(
                tab_id,
                worker_id,
                expression,
                await_promise,
                await_promise.then_some(BIDI_AWAIT_WAIT),
            )
            .await,
        // M179: the frame evaluate.
        (None, Some((frame_id, _))) => state
            .actor
            .evaluate_frame(
                frame_id,
                expression,
                await_promise,
                await_promise.then_some(BIDI_AWAIT_WAIT),
            )
            .await,
        (None, None) => state
            .actor
            .evaluate(
                target_id,
                expression,
                await_promise,
                await_promise.then_some(BIDI_AWAIT_WAIT),
                sandbox_name.clone(),
            )
            .await,
    };
    let Some(outcome) = outcome else {
        return (
            Err(BidiError::new(
                crate::protocol::error_code::UNKNOWN_ERROR,
                "engine thread is gone",
            )),
            Vec::new(),
        );
    };
    let (serialized, node_value) = match &outcome.result {
        Ok(JsValue::Object(id)) => match (worker, frame) {
            (Some((tab_id, worker_id)), _) => {
                object_result_forms_worker(
                    state,
                    tab_id,
                    worker_id,
                    *id,
                    ownership_root,
                    max_depth,
                )
                .await
            }
            (None, Some((frame_id, _))) => {
                object_result_forms_frame(state, frame_id, *id, ownership_root, max_depth)
                    .await
            }
            (None, None) => {
                object_result_forms(
                    state,
                    target_id,
                    *id,
                    ownership_root,
                    max_depth,
                    sandbox_name.as_deref(),
                )
                .await
            }
        },
        _ => (None, None),
    };
    // M111: console / error events are stamped with the realm
    // that ran (the sandbox realm id when sandboxed).
    // M120: a worker evaluate stamps with the worker realm id
    // (registered by the `WorkerCreated` broadcast or the
    // backfill — if it is somehow missing, backfill now
    // rather than stamping with the window realm).
    let realm = match (worker, frame) {
        (None, Some((frame_id, _))) => current_realm_id(state, frame_id),
        (Some((tab_id, worker_id)), _) => {
            let found = state
                .worker_realms
                .lock()
                .ok()
                .and_then(|r| r.realm_for_worker(tab_id, worker_id));
            match found {
                Some(realm) => realm,
                None => {
                    let _ = backfill_workers(state).await;
                    state
                        .worker_realms
                        .lock()
                        .ok()
                        .and_then(|r| r.realm_for_worker(tab_id, worker_id))
                        .unwrap_or_else(|| current_realm_id(state, target_id))
                }
            }
        }
        (None, None) => realm_for_sandbox(state, target_id, &sandbox_name),
    };
    // M179: frame log entries carry the frame context.
    let log_context = frame.map(|(frame_id, _)| frame_id).unwrap_or(target_id);
    events.extend(console_to_log_events(state, session, log_context, &realm, &outcome.console_new));
    // M96: console first, then the exception events.
    events.extend(errors_to_log_events(state, session, log_context, &realm, &outcome.script_errors_new));
    // M53 Tier 2: a DOM node result is a node RemoteValue, not
    // a bare object handle.
    if let Some(node_json) = node_value {
        return (
            Ok(json!({ "type": "success", "result": node_json })),
            events,
        );
    }
    (
        evaluate_outcome_to_result(&outcome, ownership_root, serialized),
        events,
    )
}

/// `script.callFunction`: call a function declaration with

/// `script.callFunction`: call a function declaration with
/// arguments and a `this` on the target. `this` must be a
/// `{handle}` (or absent) — a primitive `this` is `unsupported
/// operation` (the actor only takes an object `this`).
async fn script_call_function(
    state: &Arc<ServerState>,
    session: &Option<String>,
    params: &Value,
) -> (Result<Value, BidiError>, Vec<BidiEvent>) {
    let target_id = match parse_script_target(state, params) {
        Ok(id) => id,
        Err(e) => return (Err(e), Vec::new()),
    };
    // M111: see `script_evaluate` — the sandbox name comes
    // from `{context, sandbox}` or a `realm-N-M` target.
    let sandbox_name = match target_sandbox_name(state, params) {
        Ok(name) => name,
        Err(e) => return (Err(e), Vec::new()),
    };
    // M120: a `{realm: "realm-worker-<n>"}` target runs in a
    // worker realm (see `script_evaluate`).
    let worker = match target_worker(state, params) {
        Ok(w) => w,
        Err(e) => return (Err(e), Vec::new()),
    };
    // M179: a child-frame context/realm target.
    let frame = target_frame(state, params).await;
    let function_declaration = match params.get("functionDeclaration").and_then(|f| f.as_str()) {
        Some(f) => f.to_string(),
        None => {
            return (
                Err(BidiError::invalid_argument(
                    "missing params.functionDeclaration",
                )),
                Vec::new(),
            )
        }
    };
    let ownership_root = match parse_result_ownership(params) {
        Ok(b) => b,
        Err(e) => return (Err(e), Vec::new()),
    };
    let max_depth = match parse_serialization_options(params) {
        Ok(d) => d,
        Err(e) => return (Err(e), Vec::new()),
    };
    let await_promise = params
        .get("awaitPromise")
        .and_then(|a| a.as_bool())
        .unwrap_or(false);
    // `this`: a `{handle}` reference, a `{type: 'node',
    // sharedId}` node reference (M53 — resolved engine-side),
    // or absent (undefined this). A primitive `this` is
    // `unsupported operation` (the actor only takes an object
    // `this`).
    let mut this_arg: Option<CallArgument> = None;
    if let Some(this) = params.get("this") {
        match node_ref_to_call_arg(this) {
            Ok(Some(node_arg)) => this_arg = Some(node_arg),
            Ok(None) => {
                if let Some(handle) = this.get("handle").and_then(|h| h.as_str()) {
                    match handle.parse::<JsObjectId>() {
                        Ok(id) => this_arg = Some(CallArgument::ObjectId(id)),
                        Err(_) => {
                            return (
                                Err(BidiError::invalid_argument(format!(
                                    "this.handle is not an object id: {handle:?}"
                                ))),
                                Vec::new(),
                            )
                        }
                    }
                } else if this.get("type").is_some() {
                    return (
                        Err(BidiError::new(
                            crate::protocol::error_code::UNSUPPORTED_OPERATION,
                            "a primitive `this` is not supported (only an object handle, a node reference, or none)",
                        )),
                        Vec::new(),
                    );
                }
            }
            Err(e) => return (Err(e), Vec::new()),
        }
    }
    let mut args = Vec::new();
    if let Some(list) = params.get("arguments").and_then(|a| a.as_array()) {
        for arg in list {
            match local_value_to_call_arg(arg) {
                Ok(a) => args.push(a),
                Err(e) => return (Err(e), Vec::new()),
            }
        }
    }
    let info = match require_target(
        state,
        frame.map(|(_, tab_id)| tab_id).unwrap_or(target_id),
    )
    .await
    {
        Ok(info) => info,
        Err(_) => {
            return (
                Err(BidiError::new(
                    crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
                    format!("no such browsing context: {target_id}"),
                )),
                Vec::new(),
            );
        }
    };
    // M107: learn the sandbox (see `script_evaluate`).
    let mut events = Vec::new();
    if let Some(sandbox) = &sandbox_name {
        if let Some(ev) = learn_sandbox_event(state, session, &info, sandbox) {
            events.push(ev);
        }
    }
    let outcome = match (worker, frame) {
        // M120: the worker callFunction — no sandbox, no
        // navigation hooks.
        (Some((tab_id, worker_id)), _) => state
            .actor
            .call_function_on_worker(
                tab_id,
                worker_id,
                function_declaration,
                this_arg,
                args,
                await_promise,
                await_promise.then_some(BIDI_AWAIT_WAIT),
            )
            .await,
        // M179: the frame callFunction.
        (None, Some((frame_id, _))) => state
            .actor
            .call_function_on_frame(
                frame_id,
                function_declaration,
                this_arg,
                args,
                await_promise,
                await_promise.then_some(BIDI_AWAIT_WAIT),
            )
            .await,
        (None, None) => state
            .actor
            .call_function_on(
                target_id,
                function_declaration,
                this_arg,
                args,
                await_promise,
                await_promise.then_some(BIDI_AWAIT_WAIT),
                sandbox_name.clone(),
            )
            .await,
    };
    let Some(outcome) = outcome else {
        return (
            Err(BidiError::new(
                crate::protocol::error_code::UNKNOWN_ERROR,
                "engine thread is gone",
            )),
            Vec::new(),
        );
    };
    let (serialized, node_value) = match &outcome.result {
        Ok(JsValue::Object(id)) => match (worker, frame) {
            (Some((tab_id, worker_id)), _) => {
                object_result_forms_worker(
                    state,
                    tab_id,
                    worker_id,
                    *id,
                    ownership_root,
                    max_depth,
                )
                .await
            }
            (None, Some((frame_id, _))) => {
                object_result_forms_frame(state, frame_id, *id, ownership_root, max_depth)
                    .await
            }
            (None, None) => {
                object_result_forms(
                    state,
                    target_id,
                    *id,
                    ownership_root,
                    max_depth,
                    sandbox_name.as_deref(),
                )
                .await
            }
        },
        _ => (None, None),
    };
    // M111: console / error events are stamped with the realm
    // that ran (the sandbox realm id when sandboxed).
    // M120: a worker callFunction stamps with the worker realm
    // id (same backfill-if-missing rule as `script_evaluate`).
    let realm = match (worker, frame) {
        (None, Some((frame_id, _))) => current_realm_id(state, frame_id),
        (Some((tab_id, worker_id)), _) => {
            let found = state
                .worker_realms
                .lock()
                .ok()
                .and_then(|r| r.realm_for_worker(tab_id, worker_id));
            match found {
                Some(realm) => realm,
                None => {
                    let _ = backfill_workers(state).await;
                    state
                        .worker_realms
                        .lock()
                        .ok()
                        .and_then(|r| r.realm_for_worker(tab_id, worker_id))
                        .unwrap_or_else(|| current_realm_id(state, target_id))
                }
            }
        }
        (None, None) => realm_for_sandbox(state, target_id, &sandbox_name),
    };
    // M179: frame log entries carry the frame context.
    let log_context = frame.map(|(frame_id, _)| frame_id).unwrap_or(target_id);
    events.extend(console_to_log_events(state, session, log_context, &realm, &outcome.console_new));
    // M96: console first, then the exception events.
    events.extend(errors_to_log_events(state, session, log_context, &realm, &outcome.script_errors_new));
    // M53 Tier 2: a DOM node result is a node RemoteValue, not
    // a bare object handle.
    if let Some(node_json) = node_value {
        return (
            Ok(json!({ "type": "success", "result": node_json })),
            events,
        );
    }
    (
        evaluate_outcome_to_result(&outcome, ownership_root, serialized),
        events,
    )
}

/// `script.createRealm` (M107): create — or return the
/// existing — window sandbox realm for a browsing context.
/// There is no `script.createRealm` command in the published
/// WD (2026-02-10 TR; MDN's script-module command list has no
/// createRealm either): the WD's sandbox model is get-or-create
/// (§5.1 "get or create a sandbox realm" — a duplicate name
/// returns the existing realm, an empty name is `invalid
/// argument"), so this command implements the planned shape
/// ahead of the WD, following those semantics:
/// `{type: "window", context, sandbox}` → `{"realm": id}` plus
/// a `script.realmCreated` (with `sandbox`) on first creation
/// only; `{type: "window", context}` without a sandbox →
/// `invalid argument` (a second default realm cannot be
/// created); `{type: "dedicated-worker", ...}` →
/// `unsupported operation` (M120: workers exist, but they are
/// created with `new Worker()`, not with `createRealm` — the
/// WD has no `createRealm` for workers at all); unknown
/// `context` → `no such browsing context`; an unknown `type`
/// value → `invalid argument`.
async fn script_create_realm(
    state: &Arc<ServerState>,
    session: &Option<String>,
    params: &Value,
) -> (Result<Value, BidiError>, Vec<BidiEvent>) {
    let realm_type = match params.get("type").and_then(|t| t.as_str()) {
        Some(t) => t,
        None => {
            return (
                Err(BidiError::invalid_argument("missing params.type")),
                Vec::new(),
            );
        }
    };
    match realm_type {
        "window" => {}
        "dedicated-worker" => {
            return (
                Err(BidiError::new(
                    crate::protocol::error_code::UNSUPPORTED_OPERATION,
                    "dedicated-worker realms cannot be created with script.createRealm (workers are created with new Worker())",
                )),
                Vec::new(),
            );
        }
        other => {
            return (
                Err(BidiError::invalid_argument(format!(
                    "unknown realm type: {other:?}"
                ))),
                Vec::new(),
            );
        }
    }
    let target_id = match parse_context(params) {
        Ok(id) => id,
        Err(e) => return (Err(e), Vec::new()),
    };
    let sandbox = match params.get("sandbox").and_then(|s| s.as_str()) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => {
            return (
                Err(BidiError::invalid_argument(
                    "window realms require a non-empty params.sandbox",
                )),
                Vec::new(),
            );
        }
    };
    let info = match require_target(state, target_id).await {
        Ok(info) => info,
        Err(e) => return (Err(e), Vec::new()),
    };
    let (realm_id, is_new) = match state.sandbox_realms.lock() {
        Ok(mut registry) => registry.get_or_create(target_id, &sandbox),
        Err(_) => {
            return (
                Err(BidiError::new(
                    crate::protocol::error_code::UNKNOWN_ERROR,
                    "sandbox registry is unavailable",
                )),
                Vec::new(),
            );
        }
    };
    let mut events = Vec::new();
    if is_new && wants_event(state, session, "script.realmCreated") {
        events.push(BidiEvent::new(
            "script.realmCreated",
            realm_info_for(&info, &realm_id, Some(&sandbox)),
        ));
    }
    (Ok(json!({ "realm": realm_id })), events)
}

/// Parse the `contexts` list of `script.addPreloadScript`
/// (WD §7.6.4.1 steps 6-7, TR 2026-02-10) into tab ids.
/// Each entry must be a context-id STRING naming a live tab:
/// a non-string or non-numeric entry is `invalid argument`;
/// an unknown tab is `no such browsing context` (the plan's
/// rule — the WD's literal "get a navigable" error for an
/// unknown id is `no such frame`, §7.3.2.1 step 2, but every
/// other context-scoped Veyra command answers `no such
/// browsing context`, so this command does too; recorded in
/// the eval). An empty list is `invalid argument` (the CDDL
/// is `contexts: [+BrowsingContext]` — one or more).
/// `None` = the field is absent (global).
async fn parse_preload_contexts(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Option<Vec<u64>>, BidiError> {
    let Some(list) = params.get("contexts") else {
        return Ok(None);
    };
    let list = list.as_array().ok_or_else(|| {
        BidiError::invalid_argument("params.contexts must be an array of context-id strings")
    })?;
    if list.is_empty() {
        return Err(BidiError::invalid_argument(
            "params.contexts must not be empty (WD §7.6.4.1: contexts: [+BrowsingContext])",
        ));
    }
    let mut ids = Vec::with_capacity(list.len());
    for entry in list {
        let raw = entry.as_str().ok_or_else(|| {
            BidiError::invalid_argument(
                "params.contexts entries must be context-id strings",
            )
        })?;
        let id = raw.parse::<u64>().map_err(|_| {
            BidiError::invalid_argument(format!(
                "params.contexts entry is not a tab id: {raw:?}"
            ))
        })?;
        // Liveness: `require_target` answers `no such browsing
        // context` for an unknown tab.
        require_target(state, id).await?;
        ids.push(id);
    }
    Ok(Some(ids))
}

/// `script.addPreloadScript`: register a script that runs
/// before the document's own scripts on every later load —
/// REAL, via `Engine::add_init_script` (unlike M21's CDP
/// `createIsolatedWorld`, which returned the main context).
/// M108: `contexts` scopes the script to those tabs (the M96
/// §2.8 limitation — Puppeteer's `evaluateOnNewDocument`
/// always sends `contexts: [contextId]`); without it the
/// script is global, as before. The BiDi-registered script
/// is evaluated and, if the completion value is callable,
/// invoked (M108 — Puppeteer sends a non-invoked arrow
/// function); the CDP execute-as-script contract is
/// untouched. Validation follows WD §7.6.4.1 (TR 2026-02-10)
/// where Veyra can honor it; the honest deviations are
/// `sandbox` and non-empty `arguments` (both `unsupported
/// operation` — see below).
async fn script_add_preload_script(
    state: &Arc<ServerState>,
    session: &Option<String>,
    params: &Value,
) -> Result<Value, BidiError> {
    // M117: the script is owned by the calling session. The
    // dispatch gate already requires a live session for every
    // method except `session.new` / `session.status`, so `None`
    // is unreachable here — the check matches `session_subscribe`
    // and keeps the fn honest on its own.
    let Some(id) = session.as_ref() else {
        return Err(BidiError::invalid_session_id());
    };
    let owner = InitScriptOwner::Session(id.clone());
    let function_declaration = match params.get("functionDeclaration").and_then(|f| f.as_str()) {
        Some(f) => f.to_string(),
        None => {
            return Err(BidiError::invalid_argument(
                "missing params.functionDeclaration",
            ));
        }
    };
    // WD §7.6.4.1 step 1: `userContexts` and `contexts`
    // together are `invalid argument`. The singular
    // `userContext` is Veyra's pre-existing form (not in the
    // WD); the same rule applies to it by analogy.
    let has_contexts = params.get("contexts").is_some();
    let has_user_contexts = params.get("userContexts").is_some()
        || params.get("userContext").is_some();
    if has_contexts && has_user_contexts {
        return Err(BidiError::invalid_argument(
            "params.contexts and params.userContexts/userContext must not both be present (WD §7.6.4.1 step 1)",
        ));
    }
    let contexts = parse_preload_contexts(state, params).await?;
    // WD §7.6.4.1 step 7: `userContexts` names user contexts;
    // an unknown one is `no such user context`. M204
    // A200-M17: client-created user contexts
    // (`browser.createUserContext`) are accepted and the
    // script is scoped to them for real (engine
    // `user_contexts` filter) — the old code rejected every
    // non-"default" id and ran a "default"-scoped script
    // everywhere. An empty list is `invalid argument`
    // (CDDL `+`).
    let mut user_contexts: Option<Vec<String>> = None;
    if params.get("userContexts").is_some() {
        user_contexts = Some(
            parse_string_list(params, "userContexts")?.unwrap_or_default(),
        );
    }
    // Singular `userContext`: the pre-existing Veyra form,
    // same scope, same validation.
    if let Some(uc) = params.get("userContext") {
        let uc = uc.as_str().ok_or_else(|| {
            BidiError::invalid_argument("params.userContext must be a string")
        })?;
        user_contexts
            .get_or_insert_with(Vec::new)
            .push(uc.to_string());
    }
    if let Some(list) = &user_contexts {
        let known = state
            .actor
            .list_browser_contexts()
            .await
            .unwrap_or_default();
        for raw in list {
            if !known.contains(raw) {
                return Err(BidiError::new(
                    crate::protocol::error_code::NO_SUCH_USER_CONTEXT,
                    format!("no such user context: {raw:?}"),
                ));
            }
        }
    }
    // `sandbox` (M111 Tier 2): the WD (§7.6.4.1 step 8)
    // accepts and stores it — the script then runs in that
    // sandbox realm on every matching load (M108's refusal is
    // gone: sandbox runtimes are real now). An empty string is
    // `invalid argument` (WD §5.1: an empty sandbox name is
    // not a realm); a non-string, non-null value is `invalid
    // argument` (the CDDL is `sandbox: text`).
    let sandbox = match params.get("sandbox") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.is_empty() => {
            return Err(BidiError::invalid_argument(
                "params.sandbox must not be empty",
            ));
        }
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => {
            return Err(BidiError::invalid_argument(
                "params.sandbox must be a string",
            ));
        }
    };
    // M245 `arguments`: one channel value — the function
    // receives a send function; calling it emits
    // `script.message` on that channel. More than one
    // argument, or a non-channel argument, stays honestly
    // unsupported.
    let mut channel: Option<String> = None;
    let mut function_declaration = function_declaration;
    if let Some(args) = params.get("arguments") {
        let args = args.as_array().ok_or_else(|| {
            BidiError::invalid_argument("params.arguments must be an array of channel values")
        })?;
        if args.len() > 1 {
            return Err(BidiError::new(
                crate::protocol::error_code::UNSUPPORTED_OPERATION,
                "preload scripts with more than one channel argument are not supported",
            ));
        }
        if let Some(arg) = args.first() {
            let name = (|| {
                if arg.get("type").and_then(|t| t.as_str()) != Some("channel") {
                    return None;
                }
                arg.get("value")?
                    .get("channel")?
                    .as_str()
                    .map(|s| s.to_string())
            })();
            match name {
                Some(name) if !name.is_empty() => {
                    function_declaration = format!(
                        "(function(){{const __veyra_send=globalThis.__veyra_bidi_channel;delete globalThis.__veyra_bidi_channel;const __veyra_fn=({function_declaration});__veyra_fn(__veyra_send);}})()"
                    );
                    channel = Some(name);
                }
                _ => {
                    return Err(BidiError::invalid_argument(
                        "preload arguments must be [{type: \"channel\", value: {channel: <name>}}]",
                    ));
                }
            }
        }
    }
    let added = if channel.is_some() {
        state
            .actor
            .add_init_script_with_channel(
                function_declaration,
                contexts,
                user_contexts,
                sandbox,
                owner,
                channel,
            )
            .await
    } else {
        match user_contexts {
            Some(user_contexts) => {
                state
                    .actor
                    .add_init_script_with_user_contexts(
                        function_declaration,
                        Some(user_contexts),
                        true,
                        sandbox,
                        owner,
                    )
                    .await
            }
            None => {
                state
                    .actor
                    .add_init_script(function_declaration, contexts, true, sandbox, owner)
                    .await
            }
        }
    };
    match added {
        Some(id) => Ok(json!({ "script": id })),
        None => Err(BidiError::new(
            crate::protocol::error_code::UNKNOWN_ERROR,
            "engine thread is gone",
        )),
    }
}

/// `script.removePreloadScript`: remove a script registered by
/// `addPreloadScript`. An unknown id is `no such script` — and
/// so is another session's id: the two are indistinguishable by
/// design (M117), so one session cannot probe another session's
/// scripts. The command does not silently succeed.
async fn script_remove_preload_script(
    state: &Arc<ServerState>,
    session: &Option<String>,
    params: &Value,
) -> Result<Value, BidiError> {
    let Some(id) = session.as_ref() else {
        return Err(BidiError::invalid_session_id());
    };
    let owner = InitScriptOwner::Session(id.clone());
    let script = match params.get("script").and_then(|s| s.as_str()) {
        Some(s) => s.to_string(),
        None => return Err(BidiError::invalid_argument("missing params.script")),
    };
    match state.actor.remove_init_script_owned(script.clone(), owner).await {
        Some(true) => Ok(json!({})),
        Some(false) => Err(BidiError::new(
            crate::protocol::error_code::NO_SUCH_SCRIPT,
            format!("no such script: {script}"),
        )),
        None => Err(BidiError::new(
            crate::protocol::error_code::UNKNOWN_ERROR,
            "engine thread is gone",
        )),
    }
}

/// `script.getRealms`: the live realms — one default window
/// realm per browsing context, PLUS one entry per registered
/// sandbox of that context (M107; the sandboxed entry carries
/// the `sandbox` field, the default one does not), PLUS one
/// entry per live dedicated worker of that context (M120; the
/// worker entry carries `type: "dedicated-worker"` and the
/// required `owners` array). `context` scopes to one tab
/// (unknown tab → `no such browsing context`); `type` filters
/// (`"window"` = window + sandbox entries only,
/// `"dedicated-worker"` = worker entries only; any other type
/// yields an empty list, honestly — Veyra has no other realm
/// types).
async fn script_get_realms(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let wanted_type = params.get("type").and_then(|t| t.as_str());
    let want_window = wanted_type.map_or(true, |t| t == "window");
    let want_worker = wanted_type.map_or(true, |t| t == "dedicated-worker");
    let Some(targets) = state.actor.list_targets().await else {
        return Err(BidiError::new(
            crate::protocol::error_code::UNKNOWN_ERROR,
            "engine thread is gone",
        ));
    };
    // M120: backfill the worker registry from the engine
    // before listing — a worker created while no client was
    // connected never broadcast to this server.
    let workers = if want_worker {
        backfill_workers(state).await
    } else {
        Vec::new()
    };
    let context = params.get("context").and_then(|c| c.as_str());
    let mut realms: Vec<Value> = Vec::new();
    for t in targets.iter().filter(|t| t.kind == "page").filter(|t| {
        match context {
            Some(want) => t.target_id == want,
            None => true,
        }
    }) {
        if want_window {
            realms.push(realm_info(state, t));
            // M107: the context's sandboxes, in registration order.
            let target_id: u64 = t.target_id.parse().unwrap_or(0);
            if let Ok(registry) = state.sandbox_realms.lock() {
                for (sandbox, realm_id) in registry.sandboxes_of(target_id) {
                    realms.push(realm_info_for(t, &realm_id, Some(&sandbox)));
                }
            }
        }
        if want_worker {
            // M120: the context's workers, in registration order.
            let target_id: u64 = t.target_id.parse().unwrap_or(0);
            for (realm, owner, tab_info) in &workers {
                if tab_info.target_id.parse::<u64>().unwrap_or(0) == target_id {
                    realms.push(realm_info_for_worker(tab_info, realm, owner));
                }
            }
        }
        if want_window {
            // M179: the context's child-frame realms.
            let target_id: u64 = t.target_id.parse().unwrap_or(0);
            let user_context = t.browser_context_id.as_deref().unwrap_or("default");
            for frame in state.actor.get_frames(target_id).await.unwrap_or_default() {
                realms.push(realm_info_for_frame(state, &frame, user_context));
            }
        }
    }
    // M179: `context` may name a child frame directly.
    if let Some(want) = context {
        if realms.is_empty() {
            if let Ok(frame_id) = want.parse::<u64>() {
                if is_frame_id(frame_id) {
                    if let Some(Some(tab_id)) = state.actor.resolve_frame(frame_id).await {
                        let user_context = targets
                            .iter()
                            .find(|t| t.target_id.parse::<u64>().unwrap_or(0) == tab_id)
                            .and_then(|t| t.browser_context_id.as_deref())
                            .unwrap_or("default");
                        for frame in
                            state.actor.get_frames(tab_id).await.unwrap_or_default()
                        {
                            if frame.frame_id == frame_id {
                                realms.push(realm_info_for_frame(state, &frame, user_context));
                            }
                        }
                    }
                }
            }
        }
    }
    if context.is_some() && realms.is_empty() {
        return Err(BidiError::new(
            crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
            format!(
                "no such browsing context: {:?}",
                context.unwrap_or("")
            ),
        ));
    }
    Ok(json!({ "realms": realms }))
}

// ---------------------------------------------------------------------------
// browsingContext.locateNodes + script.disown (M53)
// ---------------------------------------------------------------------------

/// Map an engine locate/disown error to its BiDi wire code.
fn bidi_node_error(err: BidiNodeError) -> BidiError {
    match err {
        BidiNodeError::InvalidArgument(m) => BidiError::invalid_argument(m),
        BidiNodeError::InvalidSelector(m) => BidiError::invalid_selector(m),
        BidiNodeError::NoSuchHandle(m) => {
            BidiError::new(crate::protocol::error_code::NO_SUCH_HANDLE, m)
        }
        BidiNodeError::NoSuchBrowsingContext(m) => BidiError::new(
            crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
            m,
        ),
        BidiNodeError::UnsupportedOperation(m) => BidiError::new(
            crate::protocol::error_code::UNSUPPORTED_OPERATION,
            m,
        ),
    }
}

/// Parse a `browsingContext.locateNodes` locator value into the
/// engine enum. The shapes are the spec's (`css` / `xpath` /
/// `innerText` / `accessibility` / `context` — there is NO `id`
/// type in this spec version). An unknown `type` becomes
/// `BidiLocator::Unknown` (the engine answers `invalid
/// argument`); a malformed locator (missing `type` / `value`,
/// wrong field types) is `invalid argument` here.
fn parse_bidi_locator(value: &Value) -> Result<BidiLocator, BidiError> {
    let kind = value
        .get("type")
        .and_then(|t| t.as_str())
        .ok_or_else(|| BidiError::invalid_argument("locator.type is required"))?;
    let val = value
        .get("value")
        .and_then(|v| v.as_object())
        .ok_or_else(|| BidiError::invalid_argument("locator.value must be an object"))?;
    let str_field = |name: &str| -> Result<String, BidiError> {
        val.get(name)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| {
                BidiError::invalid_argument(format!("locator.value.{name} must be a string"))
            })
    };
    match kind {
        "css" => Ok(BidiLocator::Css(str_field("value")?)),
        "xpath" => Ok(BidiLocator::Xpath(str_field("value")?)),
        "innerText" => {
            let match_type = match val
                .get("matchType")
                .and_then(|m| m.as_str())
                .unwrap_or("full")
            {
                "full" => InnerTextMatch::Full,
                "partial" => InnerTextMatch::Partial,
                other => {
                    return Err(BidiError::invalid_argument(format!(
                        "innerText matchType must be 'full' or 'partial', not {other:?}"
                    )));
                }
            };
            let max_depth = match val.get("maxDepth") {
                None => None,
                Some(Value::Null) => None,
                Some(v) => Some(v.as_u64().ok_or_else(|| {
                    BidiError::invalid_argument("innerText maxDepth must be a non-negative integer")
                })? as usize),
            };
            Ok(BidiLocator::InnerText {
                value: str_field("value")?,
                ignore_case: val
                    .get("ignoreCase")
                    .and_then(|b| b.as_bool())
                    .unwrap_or(false),
                match_type,
                max_depth,
            })
        }
        "accessibility" => {
            // M164: a present-but-non-string field is
            // `invalid argument` — the old code silently
            // dropped it to None, which could turn a
            // malformed selector into a valid one (a
            // `{name: 5}` became `{}` and would then be a
            // match-all instead of an error). An explicit
            // null counts as absent, like `maxDepth`.
            let opt_str = |field: &str| -> Result<Option<String>, BidiError> {
                match val.get(field) {
                    None | Some(Value::Null) => Ok(None),
                    Some(v) => v.as_str().map(|s| Some(s.to_string())).ok_or_else(|| {
                        BidiError::invalid_argument(format!(
                            "locator.value.{field} must be a string"
                        ))
                    }),
                }
            };
            Ok(BidiLocator::Accessibility {
                name: opt_str("name")?,
                role: opt_str("role")?,
            })
        }
        "context" => Ok(BidiLocator::Context(str_field("context")?)),
        other => Ok(BidiLocator::Unknown(other.to_string())),
    }
}

/// Parse `locateNodes` `serializationOptions`: only
/// `maxDomDepth` matters (controls `children` in
/// NodeProperties; default 0 = none). `maxObjectDepth` and
/// `includeShadowTree` are accepted and ignored (Veyra has no
/// shadow DOM and never serializes nodes inline as objects).
/// A non-object value or a negative `maxDomDepth` is `invalid
/// argument`.
fn parse_locate_serialization_options(params: &Value) -> Result<u32, BidiError> {
    let Some(options) = params.get("serializationOptions") else {
        return Ok(0);
    };
    let options = match options.as_object() {
        Some(o) => o,
        None => {
            return Err(BidiError::invalid_argument(
                "serializationOptions must be an object",
            ));
        }
    };
    if let Some(shadow) = options.get("includeShadowTree").and_then(|s| s.as_str()) {
        if !matches!(shadow, "none" | "open" | "all") {
            return Err(BidiError::invalid_argument(format!(
                "includeShadowTree must be 'none', 'open' or 'all', not {shadow:?}"
            )));
        }
    }
    match options.get("maxDomDepth") {
        None | Some(Value::Null) => Ok(0),
        Some(v) => match v.as_u64() {
            Some(n) if n <= u32::MAX as u64 => Ok(n as u32),
            _ => Err(BidiError::invalid_argument(
                "maxDomDepth must be a non-negative integer",
            )),
        },
    }
}

/// Parse `locateNodes` `startNodes`: each entry is a
/// SharedReference — `sharedId` and/or `handle` (a decimal
/// object id string). Neither field is `invalid argument`
/// here; the engine resolves (and reports a stale id as
/// `no such handle`).
fn parse_start_nodes(params: &Value) -> Result<Vec<BidiStartNode>, BidiError> {
    let Some(list) = params.get("startNodes") else {
        return Ok(Vec::new());
    };
    let list = list.as_array().ok_or_else(|| {
        BidiError::invalid_argument("startNodes must be an array")
    })?;
    let mut out = Vec::with_capacity(list.len());
    for entry in list {
        let shared_id = entry
            .get("sharedId")
            .and_then(|s| s.as_str())
            .map(|s| s.to_string());
        let handle = match entry.get("handle").and_then(|h| h.as_str()) {
            Some(h) => Some(h.parse::<JsObjectId>().map_err(|_| {
                BidiError::invalid_argument(format!(
                    "start node handle is not an object id: {h:?}"
                ))
            })?),
            None => None,
        };
        if shared_id.is_none() && handle.is_none() {
            return Err(BidiError::invalid_argument(
                "start node needs sharedId or handle",
            ));
        }
        out.push(BidiStartNode { shared_id, handle });
    }
    Ok(out)
}

/// `browsingContext.locateNodes` (M53): run the locator
/// against the target tab's live DOM. The context id IS a tab
/// id string (a non-numeric one names no tab → `no such
/// browsing context`, like the `storage` partition's context
/// handling). The engine reports the rest (bad locator, stale
/// start node, unsupported locator type).
async fn browsing_context_locate_nodes(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let context = params
        .get("context")
        .and_then(|c| c.as_str())
        .ok_or_else(|| BidiError::invalid_argument("missing params.context"))?;
    let target_id: u64 = context.parse().map_err(|_| {
        BidiError::new(
            crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
            format!("no such browsing context: {context}"),
        )
    })?;
    let locator = parse_bidi_locator(
        params
            .get("locator")
            .ok_or_else(|| BidiError::invalid_argument("missing params.locator"))?,
    )?;
    let max_node_count = match params.get("maxNodeCount") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| {
            BidiError::invalid_argument("maxNodeCount must be a non-negative integer")
        })? as usize),
    };
    let max_dom_depth = parse_locate_serialization_options(params)?;
    let start_nodes = parse_start_nodes(params)?;
    // M179: a child-frame context locates in the frame
    // document.
    let locate_result = if is_frame_id(target_id) {
        state
            .actor
            .bidi_locate_nodes_frame(
                target_id,
                locator,
                max_node_count,
                max_dom_depth,
                start_nodes,
            )
            .await
    } else {
        state
            .actor
            .bidi_locate_nodes(target_id, locator, max_node_count, max_dom_depth, start_nodes)
            .await
    };
    match locate_result {
        Some(Ok(nodes)) => Ok(json!({ "nodes": nodes })),
        Some(Err(err)) => Err(bidi_node_error(err)),
        None => Err(engine_gone()),
    }
}

/// `script.disown` (M53): drop the named node mappings on the
/// target. `handles` accepts BOTH wire shapes: the spec's
/// SharedReference objects (`{sharedId}` / `{handle}`) AND
/// the bare handle-id strings Puppeteer 25.16.0's
/// `destroyHandles` actually sends.
async fn script_disown(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let target_id = parse_script_target(state, params)?;
    // M111: a handle is disowned in the realm it belongs to.
    let sandbox_name = target_sandbox_name(state, params)?;
    // M120: a `{realm: "realm-worker-<n>"}` target disowns in
    // the worker realm.
    let worker = target_worker(state, params)?;
    // M179: a child-frame target disowns in the frame realm.
    let frame = target_frame(state, params).await;
    let handles = params
        .get("handles")
        .and_then(|h| h.as_array())
        .ok_or_else(|| BidiError::invalid_argument("missing params.handles"))?;
    let mut parsed = Vec::with_capacity(handles.len());
    for h in handles {
        match h {
            Value::String(s) => {
                let id: JsObjectId = s.parse().map_err(|_| {
                    BidiError::invalid_argument(format!(
                        "disown handle is not an object id: {s:?}"
                    ))
                })?;
                parsed.push(BidiDisownHandle::Handle(id));
            }
            Value::Object(_) => {
                if let Some(shared) = h.get("sharedId").and_then(|s| s.as_str()) {
                    parsed.push(BidiDisownHandle::SharedId(shared.to_string()));
                } else if let Some(handle) = h.get("handle").and_then(|s| s.as_str()) {
                    let id: JsObjectId = handle.parse().map_err(|_| {
                        BidiError::invalid_argument(format!(
                            "disown handle is not an object id: {handle:?}"
                        ))
                    })?;
                    parsed.push(BidiDisownHandle::Handle(id));
                } else {
                    return Err(BidiError::invalid_argument(
                        "disown handle needs sharedId or handle",
                    ));
                }
            }
            _ => {
                return Err(BidiError::invalid_argument(
                    "disown handle must be a string or an object",
                ));
            }
        }
    }
    match (worker, frame) {
        (Some((tab_id, worker_id)), _) => {
            match state
                .actor
                .bidi_disown_worker(tab_id, worker_id, parsed)
                .await
            {
                Some(Ok(())) => Ok(json!({})),
                Some(Err(err)) => Err(bidi_node_error(err)),
                None => Err(engine_gone()),
            }
        }
        (None, Some((frame_id, _))) => {
            match state.actor.bidi_disown_frame(frame_id, parsed).await {
                Some(Ok(())) => Ok(json!({})),
                Some(Err(err)) => Err(bidi_node_error(err)),
                None => Err(engine_gone()),
            }
        }
        (None, None) => match state.actor.bidi_disown(target_id, parsed, sandbox_name).await {
            Some(Ok(())) => Ok(json!({})),
            Some(Err(err)) => Err(bidi_node_error(err)),
            None => Err(engine_gone()),
        },
    }
}

// ---------------------------------------------------------------------------
// Broadcast events → BiDi events (connection loop)
// ---------------------------------------------------------------------------

/// Translate one actor broadcast event to the BiDi events the
/// connection should send (already gated by this connection's
/// subscriptions — an unsubscribed event yields nothing).
/// The caller sends these AFTER the response to the command
/// that caused them (the drain in `run_connection`).
pub fn target_event_to_bidi_events(
    state: &Arc<ServerState>,
    session: &Option<String>,
    event: &TargetEvent,
) -> Vec<BidiEvent> {
    // M204 A200-M16: learn context→user-context from the
    // lifecycle broadcasts that carry it, for scope checks.
    match event {
        TargetEvent::Created { target } => remember_context_user(
            state,
            &target.target_id,
            target.browser_context_id.as_deref().unwrap_or("default"),
        ),
        TargetEvent::FrameCreated {
            info,
            browser_context_id,
        } => {
            remember_context_user(state, &info.frame_id.to_string(), browser_context_id);
            remember_context_user(state, &info.tab_id.to_string(), browser_context_id);
        }
        TargetEvent::ContextsRecreated {
            target_id,
            browser_context_id,
            ..
        }
        | TargetEvent::NavigationStarted {
            target_id,
            browser_context_id,
            ..
        }
        | TargetEvent::LoadFired {
            target_id,
            browser_context_id,
            ..
        } => remember_context_user(state, &target_id.to_string(), browser_context_id),
        _ => {}
    }
    let events = match event {
        TargetEvent::Created { target } => {
            // M63: auto-arm — an intercept added with NO
            // `contexts` covers tabs created AFTER the add
            // (the spec's model is non-snapshot:
            // `browsingContexts` is null when `contexts` is
            // absent, so the intercept applies to every
            // navigable, present and future). For each of this
            // session's intercepts whose `contexts` is None,
            // append the new target id and rearm (which
            // recomputes `armed_targets` as the union and
            // syncs the actor refcount, ≤1 unit per target
            // per session). Intercepts with explicit
            // `contexts` never auto-arm — a new tab is never
            // in their list. No session → nothing to arm for.
            // The forwarder (not the create handler) is the
            // hook point because it sees EVERY creation,
            // including tabs made via CDP or another session.
            if let Some(id) = session.as_ref() {
                if let Ok(target_id) = target.target_id.parse::<u64>() {
                    let changed = state.sessions.with_session(id, |s| {
                        let mut changed = false;
                        for icpt in s.intercepts.values_mut() {
                            if icpt.contexts.is_none() && !icpt.targets.contains(&target_id) {
                                icpt.targets.push(target_id);
                                changed = true;
                            }
                        }
                        changed
                    });
                    if changed == Some(true) {
                        rearm_session(state, id);
                    }
                }
            }
            let mut out = Vec::new();
            if wants_event(state, session, "browsingContext.contextCreated") {
                // Flat `Info` as the params (spec:
                // `ContextCreated.params` IS `BrowsingContext.Info`).
                out.push(BidiEvent::new(
                    "browsingContext.contextCreated",
                    context_info(target),
                ));
            }
            if wants_event(state, session, "script.realmCreated") {
                // Flat `RealmInfo` as the params (spec:
                // `RealmCreated.params` IS `Script.RealmInfo` —
                // same nesting bug as `contextCreated` before it:
                // Puppeteer reads `info.type` / `info.realm`
                // straight off the params).
                out.push(BidiEvent::new(
                    "script.realmCreated",
                    realm_info(state, target),
                ));
            }
            out
        }
        TargetEvent::Destroyed { target_id } => {
            let mut out = Vec::new();
            // M60: a destroyed target cannot have outstanding
            // pauses (close completes only after its
            // navigations finished), but resolve defensively:
            // a pending decision channel for this target is
            // answered Continue, its held events are dropped
            // (the tab is gone; sending them is pointless).
            if let Some(id) = session.as_ref() {
                state.sessions.with_session(id, |s| {
                    s.pending.retain(|_, (target, _, tx)| {
                        if target == target_id {
                            let _ = tx.send(InterceptDecision::cont());
                            false
                        } else {
                            true
                        }
                    });
                    s.held.retain(|_, (target, _)| target != target_id);
                });
            }
            // Deviates from the spec's flat `Info` params: the
            // `Destroyed` event carries only the id, and the full
            // `Info` (url, userContext) is gone with the tab.
            // Enriching it would mean changing the shared
            // `TargetEvent` in the FROZEN CDP crate. Puppeteer's
            // destroyed handlers read only `info.context`, so
            // this shape works; recorded in BIDI_EVALUATION §8.
            if wants_event(state, session, "browsingContext.contextDestroyed") {
                out.push(BidiEvent::new(
                    "browsingContext.contextDestroyed",
                    json!({ "context": context_id(*target_id) }),
                ));
            }
            // M107: a `realmDestroyed` per registered sandbox of
            // this target (after the default one), and the
            // registry entries are dropped — sandboxes die with
            // their browsing context. The drop happens whether
            // or not this session is subscribed (it is registry
            // hygiene, not an event); the drop is first-wins
            // across connections (see
            // `SandboxRegistry::take_for_target`).
            let sandboxes = match state.sandbox_realms.lock() {
                Ok(mut registry) => registry.take_for_target(*target_id),
                Err(_) => Vec::new(),
            };
            if wants_event(state, session, "script.realmDestroyed") {
                out.push(BidiEvent::new(
                    "script.realmDestroyed",
                    json!({ "realm": current_realm_id(state, *target_id) }),
                ));
                for (_, realm) in &sandboxes {
                    out.push(BidiEvent::new(
                        "script.realmDestroyed",
                        json!({ "realm": realm }),
                    ));
                }
            }
            out
        }
        // M179: child-frame lifecycle.
        TargetEvent::FrameCreated { info, browser_context_id } => {
            let mut out = Vec::new();
            if wants_event(state, session, "browsingContext.contextCreated") {
                out.push(BidiEvent::new(
                    "browsingContext.contextCreated",
                    json!({
                        "context": info.frame_id.to_string(),
                        "url": info.url,
                        "children": [],
                        "userContext": browser_context_id,
                        "originalOpener": null,
                        "parent": if info.parent_frame_id == 0 {
                            info.tab_id.to_string()
                        } else {
                            info.parent_frame_id.to_string()
                        },
                    }),
                ));
            }
            if wants_event(state, session, "script.realmCreated") {
                out.push(BidiEvent::new(
                    "script.realmCreated",
                    realm_info_for_frame(state, info, browser_context_id),
                ));
            }
            out
        }
        TargetEvent::FrameNavigated { info, initial } => {
            // The initial load's realmCreated rode with
            // FrameCreated; a later navigation replaces the
            // realm. M204 A200-M18: the pair names two
            // DIFFERENT ids — the engine generation in `info`
            // is the new document's, so the destroyed realm
            // is generation-1, however many navigations this
            // connection missed.
            if *initial {
                if let Ok(mut registry) = state.realm_generations.lock() {
                    registry.observe(info.frame_id, info.generation);
                }
                return Vec::new();
            }
            let user_context = remembered_user_context(state, &info.frame_id.to_string())
                .or_else(|| remembered_user_context(state, &info.tab_id.to_string()))
                .unwrap_or_else(|| "default".to_string());
            let mut out = Vec::new();
            if wants_event(state, session, "script.realmDestroyed") {
                out.push(BidiEvent::new(
                    "script.realmDestroyed",
                    json!({
                        "realm": crate::server::realm_id_at(
                            info.frame_id,
                            info.generation.saturating_sub(1),
                        )
                    }),
                ));
            }
            if wants_event(state, session, "script.realmCreated") {
                out.push(BidiEvent::new(
                    "script.realmCreated",
                    realm_info_for_frame(state, info, &user_context),
                ));
            } else if let Ok(mut registry) = state.realm_generations.lock() {
                registry.observe(info.frame_id, info.generation);
            }
            out
        }
        TargetEvent::FrameDestroyed { frame_id, .. } => {
            let mut out = Vec::new();
            if wants_event(state, session, "script.realmDestroyed") {
                out.push(BidiEvent::new(
                    "script.realmDestroyed",
                    json!({ "realm": current_realm_id(state, *frame_id) }),
                ));
            }
            if wants_event(state, session, "browsingContext.contextDestroyed") {
                out.push(BidiEvent::new(
                    "browsingContext.contextDestroyed",
                    json!({
                        "context": frame_id.to_string(),
                        "url": "",
                        "children": [],
                        "userContext": remembered_user_context(
                            state,
                            &frame_id.to_string(),
                        )
                        .unwrap_or_else(|| "default".to_string()),
                        "originalOpener": null,
                    }),
                ));
            }
            out
        }
        TargetEvent::FrameScriptErrors {
            frame_id,
            errors,
            ..
        } => errors_to_log_events(
            state,
            session,
            *frame_id,
            &current_realm_id(state, *frame_id),
            errors,
        ),
        TargetEvent::FrameConsole {
            frame_id,
            entries,
            ..
        } => console_to_log_events(
            state,
            session,
            *frame_id,
            &current_realm_id(state, *frame_id),
            entries,
        ),
        TargetEvent::InfoChanged { .. } => Vec::new(),
        // M214: BiDi file dialog — params carry the OWNER
        // context (frame id for an iframe input) so the
        // driver's per-context filter routes it to the right
        // frame; element is the node RemoteValue accept uses.
        TargetEvent::FileChooserOpened {
            target_id,
            frame_id,
            element,
            multiple,
            ..
        } => {
            if wants_event(state, session, "input.fileDialogOpened") {
                vec![BidiEvent::new(
                    "input.fileDialogOpened",
                    json!({
                        "context": frame_id.unwrap_or(*target_id).to_string(),
                        "element": element,
                        "multiple": multiple,
                    }),
                )]
            } else {
                Vec::new()
            }
        }
        // M60: a request paused for interception — the engine
        // thread is BLOCKED inside the hook until the server
        // resolves it. The pause IS a `beforeRequestSent`
        // event for BiDi, so the held RWS-derived event for
        // this request id is taken, marked blocked, and sent;
        // the decision channel is stored in this session's
        // pending table under the NETWORK request id (the id
        // Puppeteer sends back in `continueRequest` etc.).
        TargetEvent::FetchPaused {
            target_id,
            url,
            method,
            resource_type,
            network_request_id,
            decision_tx,
            // M155: the defensive build below needs the id —
            // the held event already carries it (see
            // `network_bidi_events`), but a missing held event
            // must not produce a context-less blocked event.
            browser_context_id,
            ..
        } => {
            let matching = matching_intercept_ids(state, session, *target_id);
            if matching.is_empty() {
                // No intercept matches on this session (wrong
                // context, or removed mid-navigation):
                // auto-continue ONLY when no OTHER side would
                // emit for this pause (M165 B1) — a CDP session
                // with a matching Fetch pattern, or another
                // BiDi session with a matching intercept,
                // answers it instead. The old comment ("the
                // pause belongs to another session, which
                // answers it") was wrong in the M146 §5.3 way:
                // this arm auto-continued unconditionally, so
                // a CDP-armed pause was pre-empted before the
                // CDP side ever saw it.
                if !state.actor.would_emit_pause(
                    *target_id,
                    InterceptPhase::Request,
                    url,
                ) {
                    let _ = decision_tx.send(InterceptDecision::cont());
                }
                Vec::new()
            } else {
                // Take the held event (or build one
                // defensively from the pause fields — the RWS
                // always precedes the pause when armed, but a
                // missing held event must not hang the
                // engine). The defensive build takes its body
                // size from the RWS table (0 when the session
                // never saw the RWS).
                let mut blocked = match take_held_raw(state, session, network_request_id) {
                    Some(ev) => ev,
                    None => bidi_before_request_sent(
                        *target_id,
                        network_request_id,
                        url,
                        method,
                        kind_from_resource_type(resource_type),
                        0,
                        epoch_now(),
                        request_method_and_size(state, session, network_request_id).1,
                        browser_context_id,
                    ),
                };
                blocked.params["isBlocked"] = json!(true);
                blocked.params["intercepts"] = json!(matching);
                if let Some(id) = session.as_ref() {
                    state.sessions.with_session(id, |s| {
                        s.pending.insert(
                            network_request_id.clone(),
                            (*target_id, InterceptPhase::Request, decision_tx.clone()),
                        );
                    });
                }
                // The blocked event is sent REGARDLESS of the
                // `network` subscription (deviation from plan
                // §2.4, recorded in the eval): it is a
                // must-deliver control message — the client
                // cannot answer a pause it never sees, and the
                // engine thread would block until session end.
                vec![blocked]
            }
        }
        // M61: a response paused for interception — the engine
        // thread is BLOCKED inside the hook until the server
        // resolves it. Unlike the request phase there is NO
        // hold-and-replace: the pause IS the blocked
        // `responseStarted` (the engine has not emitted
        // `ResponseReceived` yet — it comes after the decision,
        // and its conversion is suppressed for this request id
        // so the response is not reported twice).
        TargetEvent::ResponsePaused {
            target_id,
            url,
            method,
            resource_type,
            network_request_id,
            status,
            headers,
            from_cache,
            version,
            redirect_count,
            body_len,
            decision_tx,
            browser_context_id,
            ..
        } => {
            let matching = matching_intercept_ids_for_phase(
                state,
                session,
                *target_id,
                "responseStarted",
            );
            if matching.is_empty() {
                // No intercept matches on this session:
                // auto-continue ONLY when no other side would
                // emit for this pause (M165 B2 — same rule as
                // `FetchPaused`: a CDP session cannot answer a
                // response pause, but another BiDi session
                // with a matching `responseStarted` intercept
                // can, and this arm must not pre-empt it).
                if !state.actor.would_emit_pause(
                    *target_id,
                    InterceptPhase::Response,
                    url,
                ) {
                    let _ = decision_tx.send(InterceptDecision::cont());
                }
                Vec::new()
            } else {
                let mut out = Vec::new();
                // Flush the held `beforeRequestSent` FIRST:
                // the driver creates the Request from it, so a
                // blocked `responseStarted` without a preceding
                // RWS is unroutable (Puppeteer silently drops
                // it — the navigate then hangs with no handler
                // ever firing). Ungated (`take_held_raw`): the
                // RWS is a prerequisite of this must-deliver
                // blocked event, not an ordinary subscribed
                // event — dropping it here would strand the
                // pause. The pump sends the whole batch live
                // when it contains a blocked event, so the
                // order survives the deferred queue.
                if let Some(held) =
                    take_held_raw(state, session, network_request_id)
                {
                    out.push(held);
                }
                let kind = kind_from_resource_type(resource_type);
                // Pause time: the engine has no timestamp for
                // the pause (it is not a network event), so
                // both the event timestamp and the request's
                // `timeOrigin` are now.
                let now = epoch_ms();
                let header_map: serde_json::Map<String, Value> = headers
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                    .collect();
                let response_json = json!({
                    "url": url,
                    "status": status,
                    "statusText": status_text(*status),
                    "headers": header_map,
                    "mimeType": content_type_of(headers),
                    "encodedDataLength": body_len,
                });
                let blocked = BidiEvent::new(
                    "network.responseStarted",
                    json!({
                        "context": context_id(*target_id),
                        "userContext": browser_context_id,
                        "navigation": navigation_for(kind, network_request_id),
                        "redirectCount": redirect_count,
                        "request": bidi_request(
                            network_request_id,
                            url,
                            method,
                            kind,
                            now as i64,
                            // M65: the body length comes from the
                            // RWS table (the pause carries no body).
                            request_method_and_size(state, session, network_request_id).1,
                        ),
                        "response": bidi_response(&response_json, version, *from_cache),
                        "timestamp": now,
                        "isBlocked": true,
                        "intercepts": matching,
                    }),
                );
                if let Some(id) = session.as_ref() {
                    state.sessions.with_session(id, |s| {
                        s.pending.insert(
                            network_request_id.clone(),
                            (*target_id, InterceptPhase::Response, decision_tx.clone()),
                        );
                        // The later `ResponseReceived` for this
                        // id is the same response — suppress its
                        // conversion (consumed in
                        // `network_bidi_events`).
                        s.response_started_blocked
                            .insert(network_request_id.clone());
                    });
                }
                // Same must-deliver rule as the blocked
                // `beforeRequestSent`: sent regardless of the
                // `network` subscription.
                out.push(blocked);
                out
            }
        }
        TargetEvent::AuthPaused {
            target_id,
            url,
            method,
            resource_type,
            network_request_id,
            status,
            headers,
            challenges,
            from_cache,
            version,
            redirect_count,
            body_len,
            decision_tx,
            browser_context_id,
            ..
        } => {
            let matching = matching_intercept_ids_for_phase(
                state,
                session,
                *target_id,
                "authRequired",
            );
            if matching.is_empty() {
                // No intercept matches on this session:
                // auto-continue ONLY when no other side would
                // emit for this pause (M165 B3 — same rule as
                // `FetchPaused`: a CDP session with
                // `handleAuthRequests`, or another BiDi session
                // with a matching `authRequired` intercept,
                // answers it instead).
                if !state.actor.would_emit_pause(
                    *target_id,
                    InterceptPhase::Auth,
                    url,
                ) {
                    let _ = decision_tx.send(InterceptDecision::cont());
                }
                Vec::new()
            } else {
                let mut out = Vec::new();
                // Flush the held `beforeRequestSent` FIRST:
                // the driver creates the Request from it, so a
                // blocked `authRequired` without a preceding
                // RWS is unroutable (Puppeteer's `authRequired`
                // handler only fires for a request it already
                // knows — `bidi/core/Request.js:108` checks the
                // id against its own table). Ungated
                // (`take_held_raw`): the RWS is a prerequisite
                // of this must-deliver blocked event, not an
                // ordinary subscribed event.
                if let Some(held) =
                    take_held_raw(state, session, network_request_id)
                {
                    out.push(held);
                }
                let kind = kind_from_resource_type(resource_type);
                // Pause time: same rule as `ResponsePaused` —
                // the engine has no timestamp for the pause, so
                // both the event timestamp and the request's
                // `timeOrigin` are now.
                let now = epoch_ms();
                let header_map: serde_json::Map<String, Value> = headers
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                    .collect();
                let response_json = json!({
                    "url": url,
                    "status": status,
                    "statusText": status_text(*status),
                    "headers": header_map,
                    "mimeType": content_type_of(headers),
                    "encodedDataLength": body_len,
                });
                // `bidi_response` builds the fixed ResponseData
                // shape and drops unknown fields, so
                // `authChallenges` is added post-hoc: the helper
                // still builds the shape — the arm does NOT
                // hand-build the response JSON.
                let mut response = bidi_response(&response_json, version, *from_cache);
                response["authChallenges"] = json!(challenges
                    .iter()
                    .map(|(scheme, realm)| json!({ "scheme": scheme, "realm": realm }))
                    .collect::<Vec<_>>());
                let blocked = BidiEvent::new(
                    "network.authRequired",
                    json!({
                        "context": context_id(*target_id),
                        "userContext": browser_context_id,
                        "navigation": navigation_for(kind, network_request_id),
                        "redirectCount": redirect_count,
                        "request": bidi_request(
                            network_request_id,
                            url,
                            method,
                            kind,
                            now as i64,
                            // M65: the body length comes from the
                            // RWS table (the pause carries no body).
                            request_method_and_size(state, session, network_request_id).1,
                        ),
                        "response": response,
                        "timestamp": now,
                        "isBlocked": true,
                        "intercepts": matching,
                    }),
                );
                if let Some(id) = session.as_ref() {
                    state.sessions.with_session(id, |s| {
                        s.pending.insert(
                            network_request_id.clone(),
                            (*target_id, InterceptPhase::Auth, decision_tx.clone()),
                        );
                        // NO `response_started_blocked` marker
                        // here (M61's is for a blocked
                        // `responseStarted`): the blocked event
                        // is `authRequired`, not
                        // `responseStarted`, and the engine
                        // emits `ResponseReceived` only after
                        // the auth decision — exactly one
                        // `responseStarted` per request id falls
                        // out of the existing flow with no
                        // suppression needed.
                    });
                }
                // Same must-deliver rule as the blocked
                // `beforeRequestSent`: sent regardless of the
                // `network` subscription.
                out.push(blocked);
                out
            }
        }
        TargetEvent::NavigationStarted {
            target_id,
            url,
            loader_id,
            browser_context_id,
        } => {
            // M44: the navigation START, as its own event now
            // (it used to be synthesized inside `LoadFired`).
            // The URL is the REQUESTED one (pre-redirect);
            // Puppeteer does NOT update `#url` on this event
            // (explicit comment in its `BrowsingContext.js`),
            // so the pre-redirect URL is safe here.
            let mut out = Vec::new();
            if wants_event(state, session, "browsingContext.navigationStarted") {
                out.push(BidiEvent::new(
                    "browsingContext.navigationStarted",
                    json!({
                        "context": context_id(*target_id),
                        "userContext": browser_context_id,
                        "navigation": loader_id,
                        "timestamp": epoch_ms(),
                        "url": url,
                    }),
                ));
            }
            out
        }
        TargetEvent::NavigationCommitted {
            target_id,
            url,
            loader_id,
            browser_context_id,
        } => {
            // M98: the navigation COMMIT — the document
            // response was received and the load will proceed.
            // The URL is the FINAL one (post-redirect);
            // Puppeteer records the commit from this event
            // (`Navigation.js`: ignored when `navigation` is
            // null) and `Frame.#waitForNavigation` waits for
            // it before the load wait — without it every
            // `page.goto` over BiDi hangs (M97).
            if let Ok(mut urls) = state.last_urls.lock() {
                urls.insert(context_id(*target_id), url.clone());
            }
            let mut out = Vec::new();
            if wants_event(state, session, "browsingContext.navigationCommitted") {
                out.push(BidiEvent::new(
                    "browsingContext.navigationCommitted",
                    json!({
                        "context": context_id(*target_id),
                        "userContext": browser_context_id,
                        "navigation": loader_id,
                        "timestamp": epoch_ms(),
                        "url": url,
                    }),
                ));
            }
            out
        }
        TargetEvent::DomContentLoaded {
            target_id,
            url,
            loader_id,
            browser_context_id,
        } => {
            // M44: early DCL, as its own event now. The URL is
            // the FINAL one — Puppeteer DOES set `#url` from
            // this event, and the final URL is correct.
            let mut out = Vec::new();
            if wants_event(state, session, "browsingContext.domContentLoaded") {
                out.push(BidiEvent::new(
                    "browsingContext.domContentLoaded",
                    json!({
                        "context": context_id(*target_id),
                        "userContext": browser_context_id,
                        "navigation": loader_id,
                        "timestamp": epoch_ms(),
                        "url": url,
                    }),
                ));
            }
            out
        }
        // M245 events.
        TargetEvent::UserPromptOpened {
            target_id,
            browser_context_id,
            kind,
            message,
            default_value,
        } => {
            let mut out = Vec::new();
            if wants_event(state, session, "browsingContext.userPromptOpened") {
                out.push(BidiEvent::new(
                    "browsingContext.userPromptOpened",
                    json!({
                        "context": context_id(*target_id),
                        "userContext": browser_context_id,
                        "type": kind,
                        "message": message,
                        "defaultValue": default_value,
                    }),
                ));
            }
            out
        }
        TargetEvent::UserPromptClosed {
            target_id,
            browser_context_id,
            accepted,
            user_text,
        } => {
            let mut out = Vec::new();
            if wants_event(state, session, "browsingContext.userPromptClosed") {
                out.push(BidiEvent::new(
                    "browsingContext.userPromptClosed",
                    json!({
                        "context": context_id(*target_id),
                        "userContext": browser_context_id,
                        "accepted": accepted,
                        "userText": user_text,
                    }),
                ));
            }
            out
        }
        TargetEvent::ScriptMessage {
            target_id,
            browser_context_id,
            channel,
            data,
        } => {
            let mut out = Vec::new();
            if wants_event(state, session, "script.message") {
                out.push(BidiEvent::new(
                    "script.message",
                    json!({
                        "channel": channel,
                        "data": data,
                        "source": {
                            "context": context_id(*target_id),
                            "userContext": browser_context_id,
                            "realm": current_realm_id(state, *target_id),
                        },
                    }),
                ));
            }
            out
        }
        TargetEvent::DownloadWillBegin {
            target_id,
            browser_context_id,
            url,
            filename,
        } => {
            let mut out = Vec::new();
            if wants_event(state, session, "browsingContext.downloadWillBegin") {
                out.push(BidiEvent::new(
                    "browsingContext.downloadWillBegin",
                    json!({
                        "context": context_id(*target_id),
                        "userContext": browser_context_id,
                        "navigation": null,
                        "timestamp": epoch_ms(),
                        "url": url,
                        "suggestedFilename": filename,
                    }),
                ));
            }
            out
        }
        TargetEvent::DownloadEnd {
            target_id,
            browser_context_id,
            url,
            filename,
            filepath,
            complete,
        } => {
            let mut out = Vec::new();
            if wants_event(state, session, "browsingContext.downloadEnd") {
                out.push(BidiEvent::new(
                    "browsingContext.downloadEnd",
                    json!({
                        "context": context_id(*target_id),
                        "userContext": browser_context_id,
                        "navigation": null,
                        "timestamp": epoch_ms(),
                        "url": url,
                        "status": if *complete { "complete" } else { "canceled" },
                        "filepath": filepath,
                    }),
                ));
            }
            let _ = filename;
            out
        }
        TargetEvent::NavigationAborted {
            target_id,
            browser_context_id,
            url,
        } => {
            let mut out = Vec::new();
            if wants_event(state, session, "browsingContext.navigationAborted") {
                out.push(BidiEvent::new(
                    "browsingContext.navigationAborted",
                    json!({
                        "context": context_id(*target_id),
                        "userContext": browser_context_id,
                        "navigation": null,
                        "timestamp": epoch_ms(),
                        "url": url,
                    }),
                ));
            }
            out
        }
        TargetEvent::NavigationFailed {
            target_id,
            browser_context_id,
            url,
        } => {
            let mut out = Vec::new();
            if wants_event(state, session, "browsingContext.navigationFailed") {
                out.push(BidiEvent::new(
                    "browsingContext.navigationFailed",
                    json!({
                        "context": context_id(*target_id),
                        "userContext": browser_context_id,
                        "navigation": null,
                        "timestamp": epoch_ms(),
                        "url": url,
                    }),
                ));
            }
            out
        }
        TargetEvent::NavigatedWithinDocument {
            target_id,
            url,
            browser_context_id,
        } => {
            // M57: same-document URL change
            // (`history.pushState` / `replaceState`).
            // Puppeteer sets `BrowsingContext.#url` from
            // `browsingContext.historyUpdated`, so `page.url()`
            // stays current without a navigation; its
            // `Frame.waitForNavigation` also resolves on this
            // event. `navigation` is null — no navigation
            // exists for a history-API URL change.
            let mut out = Vec::new();
            // M245: fragment-only change also emits
            // fragmentNavigated (before historyUpdated).
            let previous = state
                .last_urls
                .lock()
                .ok()
                .and_then(|mut urls| urls.insert(context_id(*target_id), url.clone()));
            if let Some(previous) = previous {
                let strip = |u: &str| u.split('#').next().unwrap_or(u).to_string();
                if previous != *url
                    && strip(&previous) == strip(url)
                    && wants_event(state, session, "browsingContext.fragmentNavigated")
                {
                    out.push(BidiEvent::new(
                        "browsingContext.fragmentNavigated",
                        json!({
                            "context": context_id(*target_id),
                            "userContext": browser_context_id,
                            "navigation": null,
                            "timestamp": epoch_ms(),
                            "url": url,
                        }),
                    ));
                }
            }
            if wants_event(state, session, "browsingContext.historyUpdated") {
                out.push(BidiEvent::new(
                    "browsingContext.historyUpdated",
                    json!({
                        "context": context_id(*target_id),
                        "userContext": browser_context_id,
                        "navigation": null,
                        "timestamp": epoch_ms(),
                        "url": url,
                    }),
                ));
            }
            out
        }
        TargetEvent::LoadFired {
            target_id,
            url,
            loader_id,
            browser_context_id,
        } => {
            let mut out = Vec::new();
            // M44: `load` ONLY now — `navigationStarted` and
            // `domContentLoaded` fire from their own events
            // above. (The BiDi connection still drains all of
            // these AFTER the navigate reply — no live
            // forwarding on the BiDi side yet, see
            // LOAD_LATENCY_EVALUATION.md §9 — so the causal
            // order is unchanged, only the source events split.)
            // Puppeteer's `page.goto` waits for a `navigation`
            // (created from `navigationStarted`) BEFORE it waits
            // for the load lifecycle — without the first event
            // `goto` times out even though the document already
            // loaded. The navigation id is the same `loader_id`
            // the navigate result returns, so clients can
            // correlate all three with the command.
            if wants_event(state, session, "browsingContext.load") {
                out.push(BidiEvent::new(
                    "browsingContext.load",
                    json!({
                        "context": context_id(*target_id),
                        "userContext": browser_context_id,
                        "navigation": loader_id,
                        "timestamp": epoch_ms(),
                        "url": url,
                    }),
                ));
            }
            out
        }
        TargetEvent::ContextsRecreated {
            target_id,
            url,
            browser_context_id,
            loader_id,
        } => {
            // M204 A200-M18: the old realm is gone and the new
            // document's realm has a NEW id — the pair names
            // two different realms. Rotation is deduped by
            // loader id, so every connection forwarding this
            // broadcast emits the same pair and the ids advance
            // exactly once. Rotation happens whether or not
            // this session subscribed (registry truth, not an
            // event side effect).
            let (old_realm, new_realm) = state
                .realm_generations
                .lock()
                .map(|mut registry| registry.rotate(*target_id, loader_id))
                .unwrap_or_else(|_| {
                    let id = current_realm_id(state, *target_id);
                    (id.clone(), id)
                });
            let mut out = Vec::new();
            if wants_event(state, session, "script.realmDestroyed") {
                out.push(BidiEvent::new(
                    "script.realmDestroyed",
                    json!({ "realm": old_realm }),
                ));
            }
            if wants_event(state, session, "script.realmCreated") {
                out.push(BidiEvent::new(
                    "script.realmCreated",
                    json!({
                        "realm": new_realm,
                        "origin": origin_of(url),
                        "type": "window",
                        "context": context_id(*target_id),
                        "userContext": browser_context_id,
                    }),
                ));
            }
            // M107: the sandbox pairs come AFTER the default
            // pair — the new runtime has to be live before
            // Puppeteer re-installs `puppeteerUtil` into it —
            // one destroy+create pair per registered sandbox of
            // this target, in registration order. M204
            // A200-M18: sandbox ids rotate too (fresh `n`).
            let rotations = state
                .sandbox_realms
                .lock()
                .map(|mut registry| registry.rotate_for_target(*target_id, loader_id))
                .unwrap_or_default();
            for (sandbox, old_realm, new_realm) in &rotations {
                if wants_event(state, session, "script.realmDestroyed") {
                    out.push(BidiEvent::new(
                        "script.realmDestroyed",
                        json!({ "realm": old_realm }),
                    ));
                }
                if wants_event(state, session, "script.realmCreated") {
                    out.push(BidiEvent::new(
                        "script.realmCreated",
                        json!({
                            "realm": new_realm,
                            "origin": origin_of(url),
                            "type": "window",
                            "context": context_id(*target_id),
                            "userContext": browser_context_id,
                            "sandbox": sandbox,
                        }),
                    ));
                }
            }
            out
        }
        // M59: BiDi network events, converted from the engine's
        // CDP-shaped `NetworkEvent`s (see `network_bidi_events`
        // below). One BiDi event per engine event, each gated by
        // its own subscription.
        TargetEvent::NetworkEvents {
            target_id,
            events,
            browser_context_id,
        } => {
            network_bidi_events(state, session, *target_id, events, browser_context_id)
        }
        // M120: dedicated-worker lifecycle + logs.
        TargetEvent::WorkerCreated {
            target_id,
            tab_id,
            worker_id,
            url,
            owner_realm: _,
            browser_context_id,
        } => {
            // Register first (idempotent): the realm id is
            // minted here so `getRealms` / evaluate see it
            // even if the client never subscribed. A poisoned
            // registry lock drops the event rather than
            // panicking the forwarder.
            let realm = match state.worker_realms.lock() {
                Ok(mut r) => r.get_or_create(*target_id, *tab_id, *worker_id),
                Err(_) => return Vec::new(),
            };
            let mut out = Vec::new();
            if wants_event(state, session, "script.realmCreated") {
                // `realm_info_for_worker` reads only the tab
                // id (context) and the URL (origin) off the
                // `TargetInfo`; the worker script URL is
                // same-origin with the document by
                // construction, so a synthetic tab info
                // carrying it gives the right origin.
                let tab_info = TargetInfo {
                    target_id: tab_id.to_string(),
                    kind: "page".to_string(),
                    title: String::new(),
                    url: url.clone(),
                    attached: false,
                    browser_context_id: Some(browser_context_id.clone()),
                    opener_id: None,
                            opener_context_id: None,
                };
                out.push(BidiEvent::new(
                    "script.realmCreated",
                    realm_info_for_worker(&tab_info, &realm, &current_realm_id(state, *tab_id)),
                ));
            }
            out
        }
        TargetEvent::WorkerDestroyed { target_id } => {
            // The registry entry is dropped whether or not
            // this session is subscribed (registry hygiene,
            // like the sandbox drop in `Destroyed`); the
            // drop is first-wins across connections. The
            // engine emits `WorkerDestroyed` for a tab's
            // workers BEFORE any tab `Destroyed`, so the tab
            // arm must NOT drop worker entries.
            let realm = state
                .worker_realms
                .lock()
                .ok()
                .and_then(|mut r| r.remove(*target_id));
            let mut out = Vec::new();
            if let Some(realm) = realm {
                if wants_event(state, session, "script.realmDestroyed") {
                    out.push(BidiEvent::new(
                        "script.realmDestroyed",
                        json!({ "realm": realm }),
                    ));
                }
            }
            out
        }
        TargetEvent::WorkerScriptErrors {
            target_id,
            tab_id,
            worker_id,
            errors,
            url: _,
        } => {
            // Register on demand (a worker created while no
            // BiDi client was connected never broadcast to
            // this server) so the log entry carries the
            // worker realm id, not the window realm id.
            let realm = match state.worker_realms.lock() {
                Ok(mut r) => r.get_or_create(*target_id, *tab_id, *worker_id),
                Err(_) => current_realm_id(state, *tab_id),
            };
            errors_to_log_events(state, session, *tab_id, &realm, errors)
        }
        TargetEvent::WorkerConsole {
            target_id,
            tab_id,
            worker_id,
            entries,
        } => {
            let realm = match state.worker_realms.lock() {
                Ok(mut r) => r.get_or_create(*target_id, *tab_id, *worker_id),
                Err(_) => current_realm_id(state, *tab_id),
            };
            console_to_log_events(state, session, *tab_id, &realm, entries)
        }
    };
    // M204 A200-M16: subscription scopes enforced here too —
    // generation gates (`wants_event`) decide whether an event
    // is built; this decides whether THIS session gets it.
    filter_subscribed_events(state, session, events)
}

// ---------------------------------------------------------------------------
// BiDi `network` module (M59)
// ---------------------------------------------------------------------------

/// Milliseconds since the Unix epoch, as BiDi wants timestamps
/// (integer ms). The engine's event timestamps are epoch seconds
/// (`f64`) — the same clock as `wall_time` (`epoch_now()`).
fn epoch_ms_f64(t: f64) -> i64 {
    (t * 1000.0) as i64
}

/// The BiDi `Network.Request` object. The engine records no
/// request headers, so `headers` is `[]` — honestly empty, never
/// guessed. `bodySize` is the real request-body length (0 for a
/// GET — M65; before M65 it was hardcoded 0 because the engine
/// issued GETs only). `timings` carries only `timeOrigin`: the
/// engine has no DNS/connect/TLS breakdown to report, and a
/// fabricated one would be worse than none (Puppeteer's
/// `request.timing()` returns this object verbatim).
fn bidi_request(
    request_id: &str,
    url: &str,
    method: &str,
    kind: NetworkKind,
    time_origin_ms: i64,
    body_size: usize,
) -> Value {
    json!({
        "request": request_id,
        "url": url,
        "method": method,
        "headers": [],
        "cookies": [],
        "destination": kind.destination(),
        "initiatorType": kind.initiator_type(),
        "bodySize": body_size,
        "timings": { "timeOrigin": time_origin_ms },
    })
}

/// The BiDi `Network.Response` object from a CDP response object
/// (the `response_json` shape): `headers` is an ARRAY of
/// `{name, value}` in BiDi, an object in CDP — converted here.
/// Duplicate names already collapsed last-wins by the CDP object
/// (the M39 limitation, unchanged).
fn bidi_response(response: &Value, protocol: &str, from_cache: bool) -> Value {
    let headers: Vec<Value> = response["headers"]
        .as_object()
        .map(|obj| {
            obj.iter()
                .map(|(name, value)| {
                    json!({"name": name, "value": value.as_str().unwrap_or("")})
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "url": response["url"].as_str().unwrap_or(""),
        "protocol": protocol,
        "status": response["status"].as_u64().unwrap_or(0),
        "statusText": response["statusText"].as_str().unwrap_or(""),
        "fromCache": from_cache,
        "headers": headers,
        "mimeType": response["mimeType"].as_str().unwrap_or(""),
        "bytesReceived": response["encodedDataLength"].as_u64().unwrap_or(0),
    })
}

/// The `no such request` error for `network.getData` (M59):
/// Puppeteer maps exactly the message `No resource with given
/// identifier found` (verbatim, `Request.js` `getResponseContent`
/// / `getRequestContent`) to `Could not load response body for
/// this request` — so the message is that string, nothing more.
fn no_such_resource() -> BidiError {
    BidiError::new(
        crate::protocol::error_code::NO_SUCH_REQUEST,
        "No resource with given identifier found",
    )
}

/// Convert one batch of engine network events to BiDi events
/// (M59). The routing index (`network_targets`) is updated for
/// every event first — even when this session is not subscribed
/// — so a later `network.getData` on this connection can route
/// by request id. The conversion itself is a pure function of
/// the event: `redirectCount`, `protocol` and `fromCache` were
/// computed once, at emission, by the engine (so a second
/// connected session converts the same event identically).
/// The BiDi `navigation` id for a network event: the document
/// request IS a navigation — its request id is the loader id, the
/// same id `browsingContext.navigate` returns and
/// `browsingContext.navigationStarted` carries (dispatch.rs:2404)
/// — and Puppeteer's `Navigation` only adopts requests whose
/// `navigation` is non-null (`core/Navigation.js:80`), so a null
/// here makes `page.goto()` return null. Subresources belong to
/// a navigation but are not one: `null`, as in Chrome. (Corrects
/// plan §2, which said `null` unconditionally.)
fn navigation_for(kind: NetworkKind, request_id: &str) -> Value {
    if kind == NetworkKind::Document {
        json!(request_id)
    } else {
        Value::Null
    }
}

/// The BiDi `network.beforeRequestSent` event for one engine
/// `RequestWillBeSent` (M59 shape, `isBlocked: false`): the
/// held event and the live event are built from the same shape
/// — the pause arm only flips `isBlocked` and adds
/// `intercepts` to the held copy.
fn bidi_before_request_sent(
    target_id: u64,
    request_id: &str,
    url: &str,
    method: &str,
    kind: NetworkKind,
    redirect_count: u32,
    wall_time: f64,
    body_size: usize,
    // M155: the owning user context — always a string in
    // Veyra (network events always have a context; the
    // spec's null case never arises here).
    user_context: &str,
) -> BidiEvent {
    BidiEvent::new(
        "network.beforeRequestSent",
        json!({
            "context": context_id(target_id),
            "userContext": user_context,
            "navigation": navigation_for(kind, request_id),
            "redirectCount": redirect_count,
            "request": bidi_request(
                request_id,
                url,
                method,
                kind,
                epoch_ms_f64(wall_time),
                body_size,
            ),
            "initiator": { "type": kind.initiator_type() },
            "timestamp": epoch_ms_f64(wall_time),
            "isBlocked": false,
        }),
    )
}

/// The (method, request-body length) a session learned for
/// `request_id` from its `requestWillBeSent` (M65): the
/// response/error conversions read it instead of hardcoding
/// `"GET"` / 0. Falls back to `("GET", 0)` when the session
/// never saw the RWS.
fn request_method_and_size(
    state: &Arc<ServerState>,
    session: &Option<String>,
    request_id: &str,
) -> (String, usize) {
    session
        .as_ref()
        .and_then(|id| {
            state
                .sessions
                .with_session(id, |s| s.request_methods.get(request_id).cloned())
                .flatten()
        })
        .unwrap_or_else(|| ("GET".to_string(), 0))
}

/// The CDP resource-type string (`FetchPaused.resource_type`)
/// back to a `NetworkKind` — only used for the defensive
/// blocked-event build when no held event exists (the RWS
/// always precedes the pause when armed, so this path should
/// never run; `"Other"` and anything unknown map to `Fetch`).
fn kind_from_resource_type(resource_type: &str) -> NetworkKind {
    match resource_type {
        "Document" => NetworkKind::Document,
        "Stylesheet" => NetworkKind::Stylesheet,
        "Script" => NetworkKind::Script,
        "Image" => NetworkKind::Image,
        _ => NetworkKind::Fetch,
    }
}

/// Take a held `beforeRequestSent` for `request_id` (M60),
/// without subscription gating — the pause path: the blocked
/// event is a must-deliver control message.
fn take_held_raw(
    state: &Arc<ServerState>,
    session: &Option<String>,
    request_id: &str,
) -> Option<BidiEvent> {
    let id = session.as_ref()?;
    state
        .sessions
        .with_session(id, |s| {
            s.held.remove(request_id).map(|(_, ev)| ev)
        })
        .flatten()
}

/// Take a held `beforeRequestSent` for `request_id`, gated on
/// the subscription (M60 — the flush path: a held event flushed
/// as a NORMAL event goes only to subscribers). When the
/// session is not subscribed the held event is dropped, not
/// kept: an unsubscribed session must not accumulate held
/// events forever.
fn take_held(
    state: &Arc<ServerState>,
    session: &Option<String>,
    request_id: &str,
) -> Option<BidiEvent> {
    if !wants_event(state, session, "network.beforeRequestSent") {
        if let Some(id) = session.as_ref() {
            state.sessions.with_session(id, |s| {
                s.held.remove(request_id);
            });
        }
        return None;
    }
    take_held_raw(state, session, request_id)
}

fn network_bidi_events(
    state: &Arc<ServerState>,
    session: &Option<String>,
    target_id: u64,
    events: &[NetworkEvent],
    // M155: threaded from `TargetEvent::NetworkEvents` — the
    // converter is sync and must not resolve it itself.
    user_context: &str,
) -> Vec<BidiEvent> {
    let mut out = Vec::new();
    for event in events {
        // Route first: `network.getData` has no context param.
        if let Ok(mut targets) = state.network_targets.lock() {
            targets.insert(event.request_id().to_string(), target_id);
        }
        // M245: mark data collected by live collectors.
        if let Ok(mut store) = state.data_collectors.lock() {
            let context = context_id(target_id);
            match event {
                NetworkEvent::RequestWillBeSent { request_id, .. } => {
                    store.mark(request_id, "request", &context, user_context);
                }
                NetworkEvent::ResponseReceived { request_id, .. } => {
                    store.mark(request_id, "response", &context, user_context);
                }
                _ => {}
            }
        }
        match event {
            NetworkEvent::RequestWillBeSent {
                request_id,
                url,
                method,
                kind,
                redirect_count,
                wall_time,
                request_body_len,
                ..
            } => {
                // M65: learn the (method, body length) for this
                // request id — the response/error conversions
                // read it back instead of hardcoding `"GET"` /
                // 0. Recorded whether the event is held or
                // emitted: the pause arms and the later RR/LF
                // conversions all read the same table.
                if let Some(id) = session.as_ref() {
                    state.sessions.with_session(id, |s| {
                        s.request_methods.insert(
                            request_id.to_string(),
                            (method.clone(), *request_body_len),
                        );
                    });
                }
                // M60/M61: hold when this session has a
                // matching intercept for the target — the pause
                // that follows IS the blocked event, and
                // emitting this one too would double-count in
                // Puppeteer (no dedup by request id — the
                // `BrowsingContext.js` handler emits `'request'`
                // for every `beforeRequestSent` with
                // `redirectCount === 0`). M61: the hold is
                // phase-agnostic — ANY intercept covering the
                // target holds the RWS, because the pump DEFERS
                // unblocked events until the command completes
                // while a blocked event goes live immediately:
                // a response-only intercept's immediately-emitted
                // RWS would still be sitting in the deferred
                // queue when the blocked `responseStarted`
                // arrives, and the driver cannot route a
                // `responseStarted` for a request it has never
                // seen (Puppeteer creates the Request from
                // `beforeRequestSent` — the response event is
                // silently dropped and the navigate hangs with
                // no handler ever firing). The held RWS is
                // flushed unblocked by the pause arm that
                // flushed unblocked by the pause arm that
                // follows (request or response phase), or by the
                // RR branch when the request is never paused.
                // (There is no `redirectCount` guard here: a
                // redirect hop's RWS is held too and flushed on
                // its response event — Puppeteer ignores
                // `redirectCount > 0` for the `'request'` emit,
                // so the extra held copy is harmless. The M60
                // comment that said otherwise was wrong.)
                if session_arms_target(state, session, target_id) {
                    let event = bidi_before_request_sent(
                        target_id,
                        request_id,
                        url,
                        method,
                        *kind,
                        *redirect_count,
                        *wall_time,
                        *request_body_len,
                        user_context,
                    );
                    if let Some(id) = session.as_ref() {
                        state.sessions.with_session(id, |s| {
                            s.held
                                .insert(request_id.to_string(), (target_id, event));
                        });
                    }
                } else if wants_event(state, session, "network.beforeRequestSent") {
                    out.push(bidi_before_request_sent(
                        target_id,
                        request_id,
                        url,
                        method,
                        *kind,
                        *redirect_count,
                        *wall_time,
                        *request_body_len,
                        user_context,
                    ));
                }
            }
            NetworkEvent::ResponseReceived {
                request_id,
                kind,
                response,
                redirect_count,
                protocol,
                from_cache,
                timestamp,
                ..
            } => {
                // M60: a held event for this request id means
                // the request was never paused (`data:` URL, an
                // ineligible subresource, a memory-served
                // traversal) — flush it unblocked first, then
                // the new event. Order is load-bearing: the RWS
                // precedes its response.
                if let Some(held) = take_held(state, session, request_id) {
                    out.push(held);
                }
                // M61: a blocked `responseStarted` was already
                // sent for this request id — the later
                // `ResponseReceived` is the SAME response, not a
                // second one. Suppress its conversion (consume
                // the marker). The held flush above still runs:
                // a never-paused held event is unrelated to the
                // blocked response.
                let response_suppressed = if let Some(id) = session.as_ref() {
                    state
                        .sessions
                        .with_session(id, |s| s.response_started_blocked.remove(request_id))
                        .unwrap_or(false)
                } else {
                    false
                };
                if !response_suppressed && wants_event(state, session, "network.responseStarted") {
                    // The request that produced this response is
                    // the hop whose URL is the response URL.
                    // M65: the method + body length come from the
                    // RWS table (never hardcoded "GET" / 0).
                    let url = response["url"].as_str().unwrap_or("");
                    let (method, body_size) =
                        request_method_and_size(state, session, request_id);
                    out.push(BidiEvent::new(
                        "network.responseStarted",
                        json!({
                            "context": context_id(target_id),
                            "userContext": user_context,
                            "navigation": navigation_for(*kind, request_id),
                            "redirectCount": redirect_count,
                            // M98 §7 (F1): `isBlocked` is a REQUIRED
                            // field on every network event
                            // (`Network.BaseParameters`). Puppeteer
                            // 25.18 overwrites `Request.#event
                            // .isBlocked` on every network event,
                            // so an omitted field becomes
                            // `undefined` and `canBeIntercepted()`
                            // fails. Ordinary (unblocked) events
                            // carry `false` here.
                            "isBlocked": false,
                            "request": bidi_request(
                                request_id,
                                url,
                                &method,
                                *kind,
                                epoch_ms_f64(*timestamp),
                                body_size,
                            ),
                            "response": bidi_response(response, protocol, *from_cache),
                            "timestamp": epoch_ms_f64(*timestamp),
                        }),
                    ));
                }
            }
            NetworkEvent::LoadingFinished {
                request_id,
                response,
                redirect_count,
                protocol,
                from_cache,
                kind,
                timestamp,
                ..
            } => {
                // M60: flush a never-paused held event first
                // (same as `ResponseReceived` above — the
                // memory-served document triplet ends here).
                if let Some(held) = take_held(state, session, request_id) {
                    out.push(held);
                }
                if wants_event(state, session, "network.responseCompleted") {
                    // M65: the method + body length come from the
                    // RWS table; the entry is dropped — the
                    // request is complete.
                    let url = response["url"].as_str().unwrap_or("");
                    let (method, body_size) = if let Some(id) = session.as_ref() {
                        state
                            .sessions
                            .with_session(id, |s| s.request_methods.remove(request_id))
                            .flatten()
                            .unwrap_or_else(|| ("GET".to_string(), 0))
                    } else {
                        ("GET".to_string(), 0)
                    };
                    out.push(BidiEvent::new(
                        "network.responseCompleted",
                        json!({
                            "context": context_id(target_id),
                            "userContext": user_context,
                            "navigation": navigation_for(*kind, request_id),
                            "redirectCount": redirect_count,
                            // M98 §7 (F1): see `responseStarted`
                            // above — `isBlocked` is required on
                            // every network event.
                            "isBlocked": false,
                            "request": bidi_request(
                                request_id,
                                url,
                                &method,
                                *kind,
                                epoch_ms_f64(*timestamp),
                                body_size,
                            ),
                            "response": bidi_response(response, protocol, *from_cache),
                            "timestamp": epoch_ms_f64(*timestamp),
                        }),
                    ));
                }
            }
            NetworkEvent::LoadingFailed {
                request_id,
                kind,
                error_text,
                url,
                redirect_count,
                timestamp,
                ..
            } => {
                // M60: flush a never-paused held event first
                // (a refused host is never paused — the hook
                // blocks only until the decision, and a failed
                // fetch has no response to wait for).
                if let Some(held) = take_held(state, session, request_id) {
                    out.push(held);
                }
                // M61: a `failRequest` decision at response
                // phase produces `LoadingFailed`, not
                // `ResponseReceived` — consume the suppression
                // marker, but the `fetchError` MUST still be
                // emitted.
                if let Some(id) = session.as_ref() {
                    state.sessions.with_session(id, |s| {
                        s.response_started_blocked.remove(request_id);
                    });
                }
                if wants_event(state, session, "network.fetchError") {
                    // M65: the method + body length come from the
                    // RWS table; the entry is dropped — the
                    // request is complete.
                    let (method, body_size) = if let Some(id) = session.as_ref() {
                        state
                            .sessions
                            .with_session(id, |s| s.request_methods.remove(request_id))
                            .flatten()
                            .unwrap_or_else(|| ("GET".to_string(), 0))
                    } else {
                        ("GET".to_string(), 0)
                    };
                    out.push(BidiEvent::new(
                        "network.fetchError",
                        json!({
                            "context": context_id(target_id),
                            "userContext": user_context,
                            "navigation": navigation_for(*kind, request_id),
                            "redirectCount": redirect_count,
                            // M98 §7 (F1): see `responseStarted`
                            // above — `isBlocked` is required on
                            // every network event.
                            "isBlocked": false,
                            "request": bidi_request(
                                request_id,
                                url,
                                &method,
                                *kind,
                                epoch_ms_f64(*timestamp),
                                body_size,
                            ),
                            "errorText": error_text,
                            "timestamp": epoch_ms_f64(*timestamp),
                        }),
                    ));
                }
            }
        }
    }
    out
}

/// `network.getData` (M59): `{dataType: "response" | "request",
/// request: <id>}` → `{bytes: {type: "string" | "base64",
/// value}}`. The body lives in the engine's per-tab network
/// log; this arm only routes (via the `network_targets` index
/// the event conversion maintains) and translates the lookup
/// result. M65: `dataType: "request"` returns the captured
/// request body — a GET's body is empty bytes, never an error;
/// only an unknown id (or a closed tab) answers the
/// no-such-resource error, the same error Puppeteer maps
/// (`Request.js` `getRequestContent` / `getResponseContent`).
/// Spec: W3C WD 2026-06-22 §7.5.5.8 — result is
/// `{bytes: BytesValue}` for both dataTypes.
// ---------------------------------------------------------------------------
// M245: remaining non-emulation BiDi surface
// ---------------------------------------------------------------------------

/// `browsingContext.handleUserPrompt`: resolve the pending
/// prompt on the context via the shared broker (never the
/// actor queue — it is blocked inside the prompt).
fn handle_user_prompt(state: &Arc<ServerState>, params: &Value) -> Result<Value, BidiError> {
    let context = parse_context(params)?;
    let accept = params
        .get("accept")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| BidiError::invalid_argument("handleUserPrompt needs a boolean accept"))?;
    let user_text = match params.get("userText") {
        Some(v) => Some(
            v.as_str()
                .ok_or_else(|| BidiError::invalid_argument("userText must be a string"))?
                .to_string(),
        ),
        None => None,
    };
    if state
        .actor
        .automation_broker()
        .handle_prompt(context, accept, user_text)
    {
        Ok(json!({}))
    } else {
        Err(BidiError::new(
            crate::protocol::error_code::NO_SUCH_ALERT,
            "no such alert",
        ))
    }
}


/// M249: emulation 1a commands. Scoping per spec:
/// contexts/userContexts optional non-empty, mutually
/// exclusive; timezone/locale/screenOrientation/
/// screenSettings REQUIRE a scope (invalid argument
/// without), touch/userAgent may be global. Unknown
/// context = `no such frame`, unknown user context =
/// `no such user context`. Four commands are explicit
/// `unsupported operation` after shape validation
/// (scrollbar/textLayout/forcedColorsTheme by spec text,
/// viewportMeta by recorded implementation choice).
async fn emulation_set(
    state: &Arc<ServerState>,
    session: &Option<String>,
    method: &str,
    params: &Value,
) -> Result<Value, BidiError> {
    let contexts = parse_string_list(params, "contexts")?;
    let user_contexts = parse_string_list(params, "userContexts")?;
    if contexts.is_some() && user_contexts.is_some() {
        return Err(BidiError::invalid_argument(
            "contexts and userContexts must not both be present",
        ));
    }
    let required_scope = matches!(
        method,
        "emulation.setTimezoneOverride"
            | "emulation.setLocaleOverride"
            | "emulation.setScreenOrientationOverride"
            | "emulation.setScreenSettingsOverride"
            | "emulation.setScriptingEnabled"
    );
    if required_scope && contexts.is_none() && user_contexts.is_none() {
        return Err(BidiError::invalid_argument(format!(
            "{method} requires contexts or userContexts"
        )));
    }
    // Validate scope targets before value handling so an
    // unknown id beats a bad value (spec order).
    let tab_ids: Option<Vec<u64>> = match &contexts {
        Some(list) => {
            let live: HashSet<String> = state
                .actor
                .list_targets()
                .await
                .unwrap_or_default()
                .iter()
                .filter(|t| t.kind == "page")
                .map(|t| t.target_id.clone())
                .collect();
            let mut ids = Vec::new();
            for context in list {
                if !live.contains(context) {
                    return Err(BidiError::new(
                        crate::protocol::error_code::NO_SUCH_FRAME,
                        format!("no such frame: {context:?}"),
                    ));
                }
                ids.push(context.parse::<u64>().map_err(|_| {
                    BidiError::invalid_argument(format!("bad context id: {context:?}"))
                })?);
            }
            Some(ids)
        }
        None => None,
    };
    if let Some(list) = &user_contexts {
        let known = state.actor.list_browser_contexts().await.unwrap_or_default();
        for user_context in list {
            if !known.contains(user_context) {
                return Err(BidiError::new(
                    crate::protocol::error_code::NO_SUCH_USER_CONTEXT,
                    format!("no such user context: {user_context:?}"),
                ));
            }
        }
    }

    let text_or_null = |name: &str| -> Result<Option<String>, BidiError> {
        match params.get(name) {
            Some(Value::Null) => Ok(None),
            Some(Value::String(v)) => Ok(Some(v.clone())),
            _ => Err(BidiError::invalid_argument(format!(
                "params.{name} must be a string or null"
            ))),
        }
    };
    let unsupported = |what: &str| -> BidiError {
        BidiError::new(
            crate::protocol::error_code::UNSUPPORTED_OPERATION,
            format!("{what} is not supported"),
        )
    };

    let (feature, value): (EmulationFeature, Option<EmulationValue>) = match method {
        "emulation.setTimezoneOverride" => {
            let tz = text_or_null("timezone")?;
            if let Some(name) = &tz {
                // Partial, recorded: Date-only, IANA names
                // only. Offset form rejected explicitly.
                let bytes = name.as_bytes();
                if bytes.len() == 6
                    && (bytes[0] == b'+' || bytes[0] == b'-')
                    && bytes[3] == b':'
                {
                    return Err(BidiError::invalid_argument(
                        "timezone offset form is not supported; use an IANA name",
                    ));
                }
            }
            (EmulationFeature::Timezone, tz.map(EmulationValue::Text))
        }
        "emulation.setLocaleOverride" => {
            let locale = text_or_null("locale")?;
            if let Some(tag) = &locale {
                let valid = {
                    let mut parts = tag.split('-');
                    let lang = parts.next().unwrap_or("");
                    (2..=3).contains(&lang.len())
                        && lang.bytes().all(|b| b.is_ascii_alphabetic())
                        && parts.all(|p| {
                            (2..=8).contains(&p.len())
                                && p.bytes().all(|b| b.is_ascii_alphanumeric())
                        })
                };
                if !valid {
                    return Err(BidiError::invalid_argument(format!(
                        "invalid locale: {tag:?}"
                    )));
                }
            }
            (EmulationFeature::Locale, locale.map(EmulationValue::Text))
        }
        "emulation.setUserAgentOverride" => (
            EmulationFeature::UserAgent,
            text_or_null("userAgent")?.map(EmulationValue::Text),
        ),
        "emulation.setTouchOverride" => {
            let value = match params.get("maxTouchPoints") {
                Some(Value::Null) => None,
                Some(v) => {
                    let n = v.as_u64().filter(|n| *n >= 1 && *n <= u32::MAX as u64);
                    match n {
                        Some(n) => Some(EmulationValue::Touch(n as u32)),
                        None => {
                            return Err(BidiError::invalid_argument(
                                "params.maxTouchPoints must be an integer >= 1 or null",
                            ))
                        }
                    }
                }
                None => {
                    return Err(BidiError::invalid_argument(
                        "params.maxTouchPoints must be an integer >= 1 or null",
                    ))
                }
            };
            (EmulationFeature::Touch, value)
        }
        "emulation.setScreenOrientationOverride" => {
            let value = match params.get("screenOrientation") {
                Some(Value::Null) => None,
                Some(obj) => {
                    let natural = obj.get("natural").and_then(|v| v.as_str());
                    let kind = obj.get("type").and_then(|v| v.as_str());
                    match (natural, kind) {
                        (Some("portrait" | "landscape"), Some(kind))
                            if matches!(
                                kind,
                                "portrait-primary"
                                    | "portrait-secondary"
                                    | "landscape-primary"
                                    | "landscape-secondary"
                            ) =>
                        {
                            Some(EmulationValue::Text(kind.to_string()))
                        }
                        _ => {
                            return Err(BidiError::invalid_argument(
                                "params.screenOrientation needs natural portrait|landscape and a valid type, or null",
                            ))
                        }
                    }
                }
                None => {
                    return Err(BidiError::invalid_argument(
                        "params.screenOrientation is required",
                    ))
                }
            };
            (EmulationFeature::Orientation, value)
        }
        "emulation.setScreenSettingsOverride" => {
            let value = match params.get("screenArea") {
                Some(Value::Null) => None,
                Some(obj) => {
                    let dim = |name: &str| {
                        obj.get(name)
                            .and_then(|v| v.as_u64())
                            .filter(|n| *n >= 1 && *n <= u32::MAX as u64)
                            .map(|n| n as u32)
                    };
                    match (dim("width"), dim("height")) {
                        (Some(w), Some(h)) => Some(EmulationValue::ScreenArea(w, h)),
                        _ => {
                            return Err(BidiError::invalid_argument(
                                "params.screenArea needs positive integer width and height, or null",
                            ))
                        }
                    }
                }
                None => {
                    return Err(BidiError::invalid_argument(
                        "params.screenArea is required",
                    ))
                }
            };
            (EmulationFeature::ScreenSettings, value)
        }
        "emulation.setGeolocationOverride" => {
            // Spec: coordinates XOR error; coordinates null
            // resets the scope. Ranges validated; accuracy
            // defaults to 1.
            let has_coords = params.get("coordinates").is_some();
            let has_error = params.get("error").is_some();
            if has_coords == has_error {
                return Err(BidiError::invalid_argument(
                    "setGeolocationOverride needs exactly one of coordinates or error",
                ));
            }
            if has_error {
                let kind = params
                    .get("error")
                    .and_then(|e| e.get("type"))
                    .and_then(|v| v.as_str());
                if kind != Some("positionUnavailable") {
                    return Err(BidiError::invalid_argument(
                        "params.error.type must be positionUnavailable",
                    ));
                }
                (
                    EmulationFeature::Geolocation,
                    Some(EmulationValue::Geolocation(
                        GeolocationOverride::PositionUnavailable,
                    )),
                )
            } else {
                match params.get("coordinates") {
                    Some(Value::Null) => (EmulationFeature::Geolocation, None),
                    Some(obj) => {
                        let num = |name: &str| obj.get(name).and_then(|v| v.as_f64());
                        let opt_num = |name: &str| -> Result<Option<f64>, BidiError> {
                            match obj.get(name) {
                                None | Some(Value::Null) => Ok(None),
                                Some(v) => v.as_f64().map(Some).ok_or_else(|| {
                                    BidiError::invalid_argument(format!(
                                        "params.coordinates.{name} must be a number or null"
                                    ))
                                }),
                            }
                        };
                        let (Some(latitude), Some(longitude)) =
                            (num("latitude"), num("longitude"))
                        else {
                            return Err(BidiError::invalid_argument(
                                "params.coordinates needs numeric latitude and longitude",
                            ));
                        };
                        let accuracy = match obj.get("accuracy") {
                            None => 1.0,
                            Some(v) => v.as_f64().ok_or_else(|| {
                                BidiError::invalid_argument(
                                    "params.coordinates.accuracy must be a number",
                                )
                            })?,
                        };
                        if !(-90.0..=90.0).contains(&latitude)
                            || !(-180.0..=180.0).contains(&longitude)
                            || accuracy < 0.0
                            || !latitude.is_finite()
                            || !longitude.is_finite()
                            || !accuracy.is_finite()
                        {
                            return Err(BidiError::invalid_argument(
                                "params.coordinates out of range (latitude -90..90, longitude -180..180, accuracy >= 0)",
                            ));
                        }
                        (
                            EmulationFeature::Geolocation,
                            Some(EmulationValue::Geolocation(
                                GeolocationOverride::Coordinates {
                                    latitude,
                                    longitude,
                                    accuracy,
                                    altitude: opt_num("altitude")?,
                                    altitude_accuracy: opt_num("altitudeAccuracy")?,
                                    heading: opt_num("heading")?,
                                    speed: opt_num("speed")?,
                                },
                            )),
                        )
                    }
                    _ => {
                        return Err(BidiError::invalid_argument(
                            "params.coordinates must be an object or null",
                        ))
                    }
                }
            }
        }
        "emulation.setMediaFeaturesOverride" => {
            // Spec: features is a map replaced whole (null
            // resets the scope); one unsupported feature =
            // unsupported operation, all-or-nothing. The
            // engine honestly evaluates exactly 2 of the 29
            // (prefers-color-scheme, prefers-reduced-motion).
            const KNOWN: &[&str] = &[
                "any-hover", "any-pointer", "color", "color-gamut",
                "color-index", "display-mode", "dynamic-range",
                "environment-blending", "forced-colors", "grid",
                "horizontal-viewport-segments", "hover",
                "inverted-colors", "monochrome", "nav-controls",
                "overflow-block", "overflow-inline", "pointer",
                "prefers-color-scheme", "prefers-contrast",
                "prefers-reduced-data", "prefers-reduced-motion",
                "prefers-reduced-transparency", "scan", "scripting",
                "update", "vertical-viewport-segments",
                "video-color-gamut", "video-dynamic-range",
            ];
            match params.get("features") {
                Some(Value::Null) => (EmulationFeature::MediaFeatures, None),
                Some(Value::Object(map)) => {
                    let mut media = MediaFeaturesOverride::default();
                    for (name, value) in map {
                        if !KNOWN.contains(&name.as_str()) {
                            return Err(BidiError::invalid_argument(format!(
                                "unknown media feature: {name:?}"
                            )));
                        }
                        if value.is_null() {
                            continue;
                        }
                        match (name.as_str(), value.as_str()) {
                            ("prefers-color-scheme", Some("light")) => {
                                media.color_scheme = Some(ColorScheme::Light)
                            }
                            ("prefers-color-scheme", Some("dark")) => {
                                media.color_scheme = Some(ColorScheme::Dark)
                            }
                            ("prefers-reduced-motion", Some("reduce")) => {
                                media.reduced_motion = Some(ReducedMotion::Reduce)
                            }
                            ("prefers-reduced-motion", Some("no-preference")) => {
                                media.reduced_motion =
                                    Some(ReducedMotion::NoPreference)
                            }
                            ("prefers-color-scheme", _) | ("prefers-reduced-motion", _) => {
                                return Err(BidiError::invalid_argument(format!(
                                    "invalid value for media feature {name:?}"
                                )));
                            }
                            _ => {
                                return Err(unsupported(&format!(
                                    "media feature {name} override"
                                )));
                            }
                        }
                    }
                    (
                        EmulationFeature::MediaFeatures,
                        Some(EmulationValue::MediaFeatures(media)),
                    )
                }
                _ => {
                    return Err(BidiError::invalid_argument(
                        "params.features must be an object or null",
                    ))
                }
            }
        }
        "emulation.setNetworkConditions" => {
            // Spec: offline only — BiDi has no latency or
            // throughput throttling on the wire.
            match params.get("networkConditions") {
                Some(Value::Null) => (EmulationFeature::NetworkConditions, None),
                Some(obj)
                    if obj.get("type").and_then(|v| v.as_str()) == Some("offline") =>
                {
                    (
                        EmulationFeature::NetworkConditions,
                        Some(EmulationValue::Offline(true)),
                    )
                }
                _ => {
                    return Err(BidiError::invalid_argument(
                        "params.networkConditions must be {type: offline} or null",
                    ))
                }
            }
        }
        "emulation.setScriptingEnabled" => {
            // Spec: enabled is false or null (true invalid);
            // scope required (checked above).
            match params.get("enabled") {
                Some(Value::Null) => (EmulationFeature::Scripting, None),
                Some(Value::Bool(false)) => (
                    EmulationFeature::Scripting,
                    Some(EmulationValue::Scripting(false)),
                ),
                _ => {
                    return Err(BidiError::invalid_argument(
                        "params.enabled must be false or null",
                    ))
                }
            }
        }
        "emulation.setScrollbarTypeOverride" => {
            match params.get("scrollbarType") {
                Some(Value::Null) => {}
                Some(Value::String(v)) if v == "classic" || v == "overlay" => {}
                _ => {
                    return Err(BidiError::invalid_argument(
                        "params.scrollbarType must be classic, overlay, or null",
                    ))
                }
            }
            return Err(unsupported("scrollbar type override"));
        }
        "emulation.setTextLayoutModeOverride" => {
            match params.get("textLayoutMode") {
                Some(Value::Null) => {}
                Some(Value::String(v)) if v == "mobile" => {}
                _ => {
                    return Err(BidiError::invalid_argument(
                        "params.textLayoutMode must be mobile or null",
                    ))
                }
            }
            return Err(unsupported("text layout mode override"));
        }
        "emulation.setForcedColorsModeThemeOverride" => {
            match params.get("theme") {
                Some(Value::Null) => {}
                Some(Value::String(v)) if v == "light" || v == "dark" => {}
                _ => {
                    return Err(BidiError::invalid_argument(
                        "params.theme must be light, dark, or null",
                    ))
                }
            }
            return Err(unsupported("forced colors mode theme override"));
        }
        "emulation.setViewportMetaOverride" => {
            match params.get("viewportMeta") {
                Some(Value::Null) | Some(Value::Bool(true)) => {}
                _ => {
                    return Err(BidiError::invalid_argument(
                        "params.viewportMeta must be true or null",
                    ))
                }
            }
            return Err(unsupported("viewport meta override"));
        }
        _ => return Err(BidiError::unknown_method(method)),
    };

    match state
        .actor
        .set_emulation(feature, value, tab_ids, user_contexts, session.clone())
        .await
    {
        Some(Ok(())) => Ok(json!({})),
        Some(Err(message)) => Err(BidiError::invalid_argument(message)),
        None => Err(engine_gone()),
    }
}

/// `network.setExtraHeaders`: exactly one scope —
/// `contexts`, `userContexts`, or neither (global).
async fn network_set_extra_headers(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let raw = params
        .get("headers")
        .and_then(|h| h.as_array())
        .ok_or_else(|| BidiError::invalid_argument("setExtraHeaders needs a headers array"))?;
    let mut headers: Vec<(String, String)> = Vec::new();
    for entry in raw {
        let name = entry
            .get("name")
            .and_then(|n| n.as_str())
            .ok_or_else(|| BidiError::invalid_argument("header needs a string name"))?;
        let value = entry
            .get("value")
            .ok_or_else(|| BidiError::invalid_argument("header needs a value"))?;
        // BytesValue: {type: "string"|"base64", value}.
        let value = match value.get("type").and_then(|t| t.as_str()) {
            Some("string") => value
                .get("value")
                .and_then(|v| v.as_str())
                .ok_or_else(|| BidiError::invalid_argument("header value.value must be a string"))?
                .to_string(),
            Some("base64") => {
                let encoded = value
                    .get("value")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        BidiError::invalid_argument("header value.value must be a string")
                    })?;
                let bytes = decode_base64(encoded).ok_or_else(|| {
                    BidiError::invalid_argument("header value is not valid base64")
                })?;
                String::from_utf8_lossy(&bytes).to_string()
            }
            _ => {
                return Err(BidiError::invalid_argument(
                    "header value.type must be \"string\" or \"base64\"",
                ))
            }
        };
        headers.push((name.to_string(), value));
    }
    let contexts = parse_string_list(params, "contexts")?;
    let user_contexts = parse_string_list(params, "userContexts")?;
    if contexts.is_some() && user_contexts.is_some() {
        return Err(BidiError::invalid_argument(
            "contexts and userContexts must not both be present",
        ));
    }
    if let Some(contexts) = contexts {
        let live = live_context_ids(state).await;
        for context in &contexts {
            if !live.contains(context) {
                return Err(BidiError::new(
                    crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
                    format!("no such browsing context: {context:?}"),
                ));
            }
            let tab_id: u64 = context.parse().map_err(|_| {
                BidiError::invalid_argument(format!("bad context id: {context:?}"))
            })?;
            state
                .actor
                .set_extra_headers(headers.clone(), None, Some(tab_id))
                .await
                .ok_or_else(engine_gone)?;
        }
    } else if let Some(user_contexts) = user_contexts {
        let known = state
            .actor
            .list_browser_contexts()
            .await
            .unwrap_or_default();
        for user_context in &user_contexts {
            if !known.contains(user_context) {
                return Err(BidiError::new(
                    crate::protocol::error_code::NO_SUCH_USER_CONTEXT,
                    format!("no such user context: {user_context:?}"),
                ));
            }
            state
                .actor
                .set_extra_headers(headers.clone(), Some(user_context.clone()), None)
                .await
                .ok_or_else(engine_gone)?;
        }
    } else {
        state
            .actor
            .set_extra_headers(headers, None, None)
            .await
            .ok_or_else(engine_gone)?;
    }
    Ok(json!({}))
}

/// One `network.addDataCollector` record (M245).
#[derive(Debug, Clone)]
pub struct DataCollector {
    pub data_types: Vec<String>,
    pub contexts: Option<Vec<String>>,
    pub user_contexts: Option<Vec<String>>,
}

/// M245: data collectors + collected marks. A request body
/// is readable via `network.getData` only when a collector
/// covering its data type + scope existed when the request /
/// response was seen (the spec model); marks are
/// `(request, dataType) -> collector ids`.
#[derive(Debug, Default)]
pub struct DataCollectors {
    collectors: HashMap<String, DataCollector>,
    collected: HashMap<(String, String), HashSet<String>>,
    next_id: u64,
}

impl DataCollectors {
    /// Mark a request/response as collected by every live
    /// collector whose scope covers it.
    pub fn mark(&mut self, request: &str, data_type: &str, context: &str, user_context: &str) {
        for (id, collector) in &self.collectors {
            if !collector.data_types.iter().any(|t| t == data_type) {
                continue;
            }
            if let Some(contexts) = &collector.contexts {
                if !contexts.iter().any(|c| c == context) {
                    continue;
                }
            }
            if let Some(user_contexts) = &collector.user_contexts {
                if !user_contexts.iter().any(|u| u == user_context) {
                    continue;
                }
            }
            self.collected
                .entry((request.to_string(), data_type.to_string()))
                .or_default()
                .insert(id.clone());
        }
    }

    fn is_collected(&self, request: &str, data_type: &str, collector: Option<&str>) -> bool {
        match self
            .collected
            .get(&(request.to_string(), data_type.to_string()))
        {
            Some(ids) => match collector {
                Some(id) => ids.contains(id),
                None => !ids.is_empty(),
            },
            None => false,
        }
    }
}

fn no_such_network_data() -> BidiError {
    BidiError::new(
        crate::protocol::error_code::NO_SUCH_NETWORK_DATA,
        "no such network data",
    )
}

fn network_add_data_collector(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let data_types = parse_string_list(params, "dataTypes")?
        .ok_or_else(|| BidiError::invalid_argument("addDataCollector needs dataTypes"))?;
    for data_type in &data_types {
        if !matches!(data_type.as_str(), "request" | "response") {
            return Err(BidiError::invalid_argument(format!(
                "dataTypes entry must be \"request\" or \"response\", got {data_type:?}"
            )));
        }
    }
    match params.get("maxEncodedDataSize") {
        Some(v) if v.as_u64().is_some() => {}
        _ => {
            return Err(BidiError::invalid_argument(
                "addDataCollector needs a numeric maxEncodedDataSize",
            ))
        }
    }
    let contexts = parse_string_list(params, "contexts")?;
    let user_contexts = parse_string_list(params, "userContexts")?;
    if contexts.is_some() && user_contexts.is_some() {
        return Err(BidiError::invalid_argument(
            "contexts and userContexts must not both be present",
        ));
    }
    let mut store = state
        .data_collectors
        .lock()
        .map_err(|_| engine_gone())?;
    store.next_id += 1;
    let id = format!("collector-{}", store.next_id);
    store.collectors.insert(
        id.clone(),
        DataCollector {
            data_types,
            contexts,
            user_contexts,
        },
    );
    Ok(json!({ "collector": id }))
}

fn network_remove_data_collector(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let id = params
        .get("collector")
        .and_then(|c| c.as_str())
        .ok_or_else(|| BidiError::invalid_argument("removeDataCollector needs a collector id"))?;
    let mut store = state
        .data_collectors
        .lock()
        .map_err(|_| engine_gone())?;
    if store.collectors.remove(id).is_none() {
        return Err(no_such_network_data());
    }
    for ids in store.collected.values_mut() {
        ids.remove(id);
    }
    Ok(json!({}))
}

fn network_disown_data(state: &Arc<ServerState>, params: &Value) -> Result<Value, BidiError> {
    let data_type = params
        .get("dataType")
        .and_then(|d| d.as_str())
        .ok_or_else(|| BidiError::invalid_argument("disownData needs a string dataType"))?;
    if !matches!(data_type, "request" | "response") {
        return Err(BidiError::invalid_argument(format!(
            "disownData dataType must be \"request\" or \"response\", got {data_type:?}"
        )));
    }
    let request = params
        .get("request")
        .and_then(|r| r.as_str())
        .ok_or_else(|| BidiError::invalid_argument("disownData needs a string request id"))?;
    let collector = params
        .get("collector")
        .and_then(|c| c.as_str())
        .ok_or_else(|| BidiError::invalid_argument("disownData needs a collector id"))?;
    let mut store = state
        .data_collectors
        .lock()
        .map_err(|_| engine_gone())?;
    if !store.collectors.contains_key(collector) {
        return Err(no_such_network_data());
    }
    let key = (request.to_string(), data_type.to_string());
    let removed = store
        .collected
        .get_mut(&key)
        .map(|ids| ids.remove(collector))
        .unwrap_or(false);
    if !removed {
        return Err(no_such_network_data());
    }
    Ok(json!({}))
}

/// `permissions.setPermission` (extension module): descriptor
/// `{name}`, state granted/denied/prompt, origin, optional
/// userContext.
async fn permissions_set_permission(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let name = params
        .get("descriptor")
        .and_then(|d| d.get("name"))
        .and_then(|n| n.as_str())
        .ok_or_else(|| BidiError::invalid_argument("setPermission needs descriptor.name"))?;
    let permission_state = params
        .get("state")
        .and_then(|s| s.as_str())
        .ok_or_else(|| BidiError::invalid_argument("setPermission needs a state"))?;
    if !matches!(permission_state, "granted" | "denied" | "prompt") {
        return Err(BidiError::invalid_argument(format!(
            "state must be granted/denied/prompt, got {permission_state:?}"
        )));
    }
    let origin = params
        .get("origin")
        .and_then(|o| o.as_str())
        .ok_or_else(|| BidiError::invalid_argument("setPermission needs an origin"))?;
    let user_context = match params.get("userContext") {
        Some(v) => v
            .as_str()
            .ok_or_else(|| BidiError::invalid_argument("userContext must be a string"))?
            .to_string(),
        None => "default".to_string(),
    };
    state
        .actor
        .set_permission(
            user_context,
            origin.to_string(),
            name.to_string(),
            permission_state.to_string(),
        )
        .await
        .ok_or_else(engine_gone)?
        .map_err(|msg| {
            if msg.contains("no such browser context") {
                BidiError::new(
                    crate::protocol::error_code::NO_SUCH_USER_CONTEXT,
                    msg,
                )
            } else {
                BidiError::new(crate::protocol::error_code::UNKNOWN_ERROR, msg)
            }
        })?;
    Ok(json!({}))
}

/// `browser.setDownloadBehavior`: downloadBehavior
/// allowed/denied/default, optional destinationFolder +
/// userContexts.
async fn browser_set_download_behavior(
    state: &Arc<ServerState>,
    params: &Value,
) -> Result<Value, BidiError> {
    let behavior = params
        .get("downloadBehavior")
        .and_then(|b| b.as_str())
        .ok_or_else(|| {
            BidiError::invalid_argument("setDownloadBehavior needs downloadBehavior")
        })?;
    if !matches!(behavior, "allowed" | "denied" | "default") {
        return Err(BidiError::invalid_argument(format!(
            "downloadBehavior must be allowed/denied/default, got {behavior:?}"
        )));
    }
    let destination_folder = match params.get("destinationFolder") {
        Some(v) => Some(
            v.as_str()
                .ok_or_else(|| {
                    BidiError::invalid_argument("destinationFolder must be a string")
                })?
                .to_string(),
        ),
        None => None,
    };
    let user_contexts = parse_string_list(params, "userContexts")?;
    if let Some(list) = &user_contexts {
        let known = state
            .actor
            .list_browser_contexts()
            .await
            .unwrap_or_default();
        for user_context in list {
            if !known.contains(user_context) {
                return Err(BidiError::new(
                    crate::protocol::error_code::NO_SUCH_USER_CONTEXT,
                    format!("no such user context: {user_context:?}"),
                ));
            }
        }
    }
    state
        .actor
        .set_download_behavior(
            behavior.to_string(),
            destination_folder,
            user_contexts,
        )
        .await
        .ok_or_else(engine_gone)?;
    Ok(json!({}))
}

async fn network_get_data(state: &Arc<ServerState>, params: &Value) -> Result<Value, BidiError> {
    let data_type = params["dataType"].as_str().ok_or_else(|| {
        BidiError::invalid_argument("network.getData needs a string dataType")
    })?;
    if !matches!(data_type, "response" | "request") {
        return Err(BidiError::invalid_argument(format!(
            "network.getData dataType must be \"response\" or \"request\", got {data_type:?}"
        )));
    }
    let request_id = params["request"].as_str().ok_or_else(|| {
        BidiError::invalid_argument("network.getData needs a string request id")
    })?;
    // M245 spec model: data is readable only when a data
    // collector covering it existed at request/response time
    // (Puppeteer registers collectors at connect). No
    // collector -> `no such network data`.
    let collector = params.get("collector").and_then(|c| c.as_str());
    {
        let store = state.data_collectors.lock().map_err(|_| engine_gone())?;
        if let Some(id) = collector {
            if !store.collectors.contains_key(id) {
                return Err(no_such_network_data());
            }
        }
        if !store.is_collected(request_id, data_type, collector) {
            return Err(no_such_network_data());
        }
    }
    let Some(target_id) = state
        .network_targets
        .lock()
        .map_err(|_| engine_gone())?
        .get(request_id)
        .copied()
    else {
        return Err(no_such_resource());
    };
    // The two dataTypes share routing, shaping and the error
    // contract — only the accessor differs.
    let lookup = if data_type == "request" {
        state
            .actor
            .get_request_body(target_id, request_id.to_string())
            .await
    } else {
        state
            .actor
            .get_response_body(target_id, request_id.to_string())
            .await
    };
    match lookup {
        Some(Some(Ok((body, base64)))) => Ok(json!({
            "bytes": {
                "type": if base64 { "base64" } else { "string" },
                "value": body,
            }
        })),
        Some(Some(Err(msg))) => {
            // The engine's two lookup failures, told apart by
            // its own message contract (`get_response_body_for`):
            // an unknown id is the no-such-resource error
            // Puppeteer maps; a known request whose body was not
            // retained (over the store cap) is reported as-is.
            if msg.contains("unknown request id") {
                Err(no_such_resource())
            } else {
                Err(BidiError::new(
                    crate::protocol::error_code::UNKNOWN_ERROR,
                    msg,
                ))
            }
        }
        // Unknown tab (closed after its events were announced).
        Some(None) => Err(no_such_resource()),
        // The engine thread is gone.
        None => Err(engine_gone()),
    }
}

/// `network.setCacheBehavior` (M62): `{cacheBehavior:
/// "default" | "bypass", contexts?}` → `{}` (W3C §7.5.5.12:
/// params are exactly `{cacheBehavior, ?contexts}`, result is
/// `EmptyResult`). `cacheBehavior` is required and must be one
/// of the two enum values — anything else is `invalid
/// argument`, never a silent accept. `contexts` absent = all
/// live targets (the M60 `addIntercept` rule — the engine flag
/// is per-tab, so the spec's global case is applied target by
/// target); each context id must resolve to a live target, else
/// `no such browsing context` (same `get_target` shape as
/// `addIntercept`). `"bypass"` sets the engine's per-tab cache
/// flag (M50, `EngineActor::set_cache_disabled`), `"default"`
/// clears it. A tab created AFTER the command defaults to
/// cache enabled — the client re-sends per context
/// (Puppeteer calls `setCacheBehavior` per page); no
/// auto-arming in this milestone (plan §2.2).
async fn network_set_cache_behavior(
    state: &Arc<ServerState>,
    session: &Option<String>,
    params: &Value,
) -> Result<Value, BidiError> {
    let Some(session_id) = session.as_ref() else {
        return Err(BidiError::invalid_session_id());
    };
    if !state.sessions.contains(session_id) {
        return Err(BidiError::invalid_session_id());
    }
    let behavior = params["cacheBehavior"].as_str().ok_or_else(|| {
        BidiError::invalid_argument("network.setCacheBehavior needs a string cacheBehavior")
    })?;
    let disabled = match behavior {
        "default" => false,
        "bypass" => true,
        other => {
            return Err(BidiError::invalid_argument(format!(
                "network.setCacheBehavior cacheBehavior must be \"default\" or \"bypass\", got {other:?}"
            )));
        }
    };
    let context_ids: Option<Vec<String>> = match params.get("contexts") {
        Some(contexts) => {
            let arr = contexts.as_array().ok_or_else(|| {
                BidiError::invalid_argument(
                    "network.setCacheBehavior contexts must be an array",
                )
            })?;
            let mut ids = Vec::new();
            for raw in arr {
                let raw = raw.as_str().ok_or_else(|| {
                    BidiError::invalid_argument(
                        "network.setCacheBehavior contexts must be context id strings",
                    )
                })?;
                ids.push(raw.to_string());
            }
            Some(ids)
        }
        None => None,
    };
    let targets: Vec<u64> = match &context_ids {
        Some(ids) => {
            let mut out = Vec::new();
            for raw in ids {
                let target_id: u64 = raw.parse().map_err(|_| {
                    BidiError::invalid_argument(format!(
                        "network.setCacheBehavior contexts entry is not a tab id: {raw:?}"
                    ))
                })?;
                match state.actor.get_target(target_id).await {
                    Some(Some(_)) => {}
                    Some(None) => {
                        return Err(BidiError::new(
                            crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
                            format!("no such browsing context: {target_id}"),
                        ));
                    }
                    None => return Err(engine_gone()),
                }
                out.push(target_id);
            }
            out
        }
        None => {
            let Some(list) = state.actor.list_targets().await else {
                return Err(engine_gone());
            };
            list.iter()
                .filter_map(|t| t.target_id.parse::<u64>().ok())
                .collect()
        }
    };
    for target in targets {
        if state
            .actor
            .set_cache_disabled(target, disabled)
            .await
            .is_none()
        {
            return Err(engine_gone());
        }
    }
    Ok(json!({}))
}

/// Parse a `context` param for the input commands. Unlike
/// `parse_context` (which reports `invalid argument`), the
/// input commands follow the plan's validation order: a
/// missing / unparseable / unknown context is `no such
/// browsing context` (the spec's remote-end step "get input
/// state" fails on the context, not on the argument shape).
fn parse_input_context(params: &Value) -> Result<u64, BidiError> {
    let raw = params.get("context").and_then(|c| c.as_str());
    match raw.and_then(|r| r.parse::<u64>().ok()) {
        Some(id) => Ok(id),
        None => Err(BidiError::new(
            crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
            format!(
                "no such browsing context: {:?}",
                raw.unwrap_or("<missing>")
            ),
        )),
    }
}

/// `input.performActions` (M67, W3C §7.9.3.1): `{context,
/// actions}` → `{}`. Validation order: session → context →
/// the whole `actions` array (see `crate::input::
/// extract_actions` — malformed beats unsupported, and the
/// dispatch itself runs tick by tick in call order).
async fn input_perform_actions(
    state: &Arc<ServerState>,
    session: &Option<String>,
    params: &Value,
) -> Result<Value, BidiError> {
    let Some(session_id) = session.as_ref() else {
        return Err(BidiError::invalid_session_id());
    };
    if !state.sessions.contains(session_id) {
        return Err(BidiError::invalid_session_id());
    }
    let target_id = parse_input_context(params)?;
    let _ = require_target(state, target_id).await?;
    let actions = params.get("actions").ok_or_else(|| {
        BidiError::invalid_argument("input.performActions needs an actions array")
    })?;
    let plans = crate::input::extract_actions(actions)?;
    crate::input::perform_actions(state, session_id, target_id, plans).await
}

/// `input.releaseActions` (M67, W3C §7.9.3.2): `{context}` →
/// `{}`. Undoes whatever this session still holds on the
/// context (keys/buttons in reverse down order), then drops
/// the context's input state. A context with no state is
/// still `{}` — nothing held is nothing to release.
async fn input_release_actions(
    state: &Arc<ServerState>,
    session: &Option<String>,
    params: &Value,
) -> Result<Value, BidiError> {
    let Some(session_id) = session.as_ref() else {
        return Err(BidiError::invalid_session_id());
    };
    if !state.sessions.contains(session_id) {
        return Err(BidiError::invalid_session_id());
    }
    let target_id = parse_input_context(params)?;
    let _ = require_target(state, target_id).await?;
    crate::input::release_actions(state, session_id, target_id).await
}

/// `input.setFiles` (M195, W3C §7.9.3.3): `{context,
/// element: {sharedId}, files: [path...]}` → `{}`. The paths
/// are read server-side (like the CDP twin); an unknown
/// sharedId is `no such element`, a non-file-input element
/// or unreadable path is `invalid argument`.
async fn input_set_files(
    state: &Arc<ServerState>,
    session: &Option<String>,
    params: &Value,
) -> Result<Value, BidiError> {
    let Some(session_id) = session.as_ref() else {
        return Err(BidiError::invalid_session_id());
    };
    if !state.sessions.contains(session_id) {
        return Err(BidiError::invalid_session_id());
    }
    let target_id = parse_input_context(params)?;
    // M214: context may be a child frame (iframe file
    // chooser); the actor resolves frame -> tab and errors
    // honestly when neither exists.
    let shared_id = params
        .get("element")
        .and_then(|e| e.get("sharedId"))
        .and_then(|s| s.as_str())
        .ok_or_else(|| {
            BidiError::invalid_argument("input.setFiles needs element.sharedId")
        })?
        .to_string();
    let paths: Vec<String> = match params.get("files").and_then(|f| f.as_array()) {
        Some(arr) => {
            let mut paths = Vec::new();
            for item in arr {
                match item.as_str() {
                    Some(path) => paths.push(path.to_string()),
                    None => {
                        return Err(BidiError::invalid_argument(
                            "input.setFiles files must be path strings",
                        ));
                    }
                }
            }
            paths
        }
        None => {
            return Err(BidiError::invalid_argument(
                "input.setFiles needs a files array",
            ));
        }
    };
    let files = veyra_devtools::actor::read_selected_files(&paths)
        .map_err(BidiError::invalid_argument)?;
    match state.actor.bidi_set_files(target_id, shared_id, files).await {
        Some(Ok(())) => Ok(json!({})),
        Some(Err((code, message))) => Err(BidiError::new(
            match code {
                "no such element" => crate::protocol::error_code::NO_SUCH_ELEMENT,
                "no such browsing context" => {
                    crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT
                }
                _ => crate::protocol::error_code::INVALID_ARGUMENT,
            },
            message,
        )),
        None => Err(engine_gone()),
    }
}

/// `network.addIntercept` (M60): `{phases, contexts?,
/// urlPatterns?}` → `{intercept}`. The id is server-minted
/// (`intercept-{n}`, a process counter like the CDP one — it
/// only needs to be unique per server). Tier 1 accepts ONLY
/// the `beforeRequestSent` phase (M60) and `responseStarted`
/// (M61) and `authRequired` (M64): any other phase is an
/// honest `invalid argument` (never a silent accept-and-ignore),
/// and non-empty `urlPatterns` are an honest `invalid argument`
/// (BiDi URL patterns are structured objects, NOT CDP globs —
/// the `url_pattern_matches` matcher must NOT be reused for
/// them). `contexts` absent = all live targets (M63: a tab
/// created later IS auto-armed when no `contexts` were given);
/// an unknown context is `no such browsing context`. Arming is
/// per target via the actor's shared refcount set (M50): the
/// hook itself is installed per navigation inside the shared
/// `navigate_with_loader`, so arming mid-navigation only affects
/// the NEXT navigation (same as CDP's `Fetch.enable`
/// mid-navigation).
static NEXT_INTERCEPT: AtomicU64 = AtomicU64::new(1);

async fn network_add_intercept(
    state: &Arc<ServerState>,
    session: &Option<String>,
    params: &Value,
) -> Result<Value, BidiError> {
    let Some(session_id) = session.as_ref() else {
        return Err(BidiError::invalid_session_id());
    };
    if !state.sessions.contains(session_id) {
        return Err(BidiError::invalid_session_id());
    }
    let phases_arr = params
        .get("phases")
        .and_then(|p| p.as_array())
        .ok_or_else(|| {
            BidiError::invalid_argument("network.addIntercept needs a phases array")
        })?;
    if phases_arr.is_empty() {
        return Err(BidiError::invalid_argument(
            "network.addIntercept needs a non-empty phases array",
        ));
    }
    let mut phases = Vec::new();
    for phase in phases_arr {
        let phase = phase.as_str().ok_or_else(|| {
            BidiError::invalid_argument("network.addIntercept phases must be strings")
        })?;
        if phase != "beforeRequestSent" && phase != "responseStarted" && phase != "authRequired"
        {
            return Err(BidiError::invalid_argument(format!(
                "network.addIntercept phase {phase:?} is not supported (only \"beforeRequestSent\", \"responseStarted\" and \"authRequired\" in Tier 1)"
            )));
        }
        phases.push(phase.to_string());
    }
    if let Some(patterns) = params.get("urlPatterns").and_then(|p| p.as_array()) {
        if !patterns.is_empty() {
            return Err(BidiError::invalid_argument(
                "network.addIntercept urlPatterns are not supported (structured BiDi URL patterns, not CDP globs)",
            ));
        }
    }
    let context_ids: Option<Vec<String>> = match params.get("contexts") {
        Some(contexts) => {
            let arr = contexts.as_array().ok_or_else(|| {
                BidiError::invalid_argument("network.addIntercept contexts must be an array")
            })?;
            let mut ids = Vec::new();
            for raw in arr {
                let raw = raw.as_str().ok_or_else(|| {
                    BidiError::invalid_argument(
                        "network.addIntercept contexts must be context id strings",
                    )
                })?;
                ids.push(raw.to_string());
            }
            Some(ids)
        }
        None => None,
    };
    let targets: Vec<u64> = match &context_ids {
        Some(ids) => {
            let mut out = Vec::new();
            for raw in ids {
                let target_id: u64 = raw.parse().map_err(|_| {
                    BidiError::invalid_argument(format!(
                        "network.addIntercept contexts entry is not a tab id: {raw:?}"
                    ))
                })?;
                match state.actor.get_target(target_id).await {
                    Some(Some(_)) => {}
                    Some(None) => {
                        return Err(BidiError::new(
                            crate::protocol::error_code::NO_SUCH_BROWSING_CONTEXT,
                            format!("no such browsing context: {target_id}"),
                        ));
                    }
                    None => return Err(engine_gone()),
                }
                out.push(target_id);
            }
            out
        }
        None => {
            let Some(list) = state.actor.list_targets().await else {
                return Err(engine_gone());
            };
            list.iter()
                .filter_map(|t| t.target_id.parse::<u64>().ok())
                .collect()
        }
    };
    let intercept_id = format!(
        "intercept-{}",
        NEXT_INTERCEPT.fetch_add(1, Ordering::Relaxed)
    );
    let inserted = state.sessions.with_session(session_id, |s| {
        s.intercepts.insert(
            intercept_id.clone(),
            Intercept {
                phases,
                contexts: context_ids,
                targets,
            },
        );
    });
    if inserted.is_none() {
        return Err(BidiError::invalid_session_id());
    }
    rearm_session(state, session_id);
    Ok(json!({ "intercept": intercept_id }))
}

/// `network.removeIntercept` (M60): `{intercept}` → `{}`.
/// Unknown id is the new `no such intercept` error.
/// Removing the last intercept covering a target disarms it
/// (actor refcount −1) and resolves that target's pending
/// pauses to Continue + flushes its held events unblocked
/// (returned as dispatch events, sent right after the reply) —
/// the engine thread must never block on a pause whose
/// intercept is gone.
fn network_remove_intercept(
    state: &Arc<ServerState>,
    session: &Option<String>,
    params: &Value,
) -> (Result<Value, BidiError>, Vec<BidiEvent>) {
    let Some(session_id) = session.as_ref() else {
        return (Err(BidiError::invalid_session_id()), Vec::new());
    };
    let Some(intercept_id) = params.get("intercept").and_then(|i| i.as_str()) else {
        return (
            Err(BidiError::invalid_argument(
                "network.removeIntercept needs a string intercept id",
            )),
            Vec::new(),
        );
    };
    let removed = state.sessions.with_session(session_id, |s| {
        let Some(icpt) = s.intercepts.remove(intercept_id) else {
            return None;
        };
        let still: HashSet<u64> = s
            .intercepts
            .values()
            .flat_map(|i| i.targets.iter().copied())
            .collect();
        let disarmed: Vec<u64> = icpt
            .targets
            .iter()
            .copied()
            .filter(|t| !still.contains(t))
            .collect();
        for target in &disarmed {
            s.armed_targets.remove(target);
        }
        let mut flushed = Vec::new();
        s.pending.retain(|_, (target, _, tx)| {
            if disarmed.contains(target) {
                let _ = tx.send(InterceptDecision::cont());
                false
            } else {
                true
            }
        });
        s.held.retain(|_, (target, event)| {
            if disarmed.contains(target) {
                flushed.push(event.clone());
                false
            } else {
                true
            }
        });
        Some((disarmed, flushed))
    });
    match removed {
        None => (Err(BidiError::invalid_session_id()), Vec::new()),
        Some(None) => (
            Err(BidiError::new(
                crate::protocol::error_code::NO_SUCH_INTERCEPT,
                format!("no such intercept: {intercept_id}"),
            )),
            Vec::new(),
        ),
        Some(Some((disarmed, flushed))) => {
            for target in disarmed {
                state.actor.set_interception_enabled(target, false);
            }
            // M165 D4: the pause matchers ride the same
            // transition — a target dropped by every intercept
            // loses its matcher (and a target still covered
            // keeps the matcher rebuilt from the remaining
            // intercepts' phase sets).
            refresh_pause_matchers(state, session_id);
            (Ok(json!({})), flushed)
        }
    }
}

/// The five decision commands (M60 + M61 `continueResponse` +
/// M64 `continueWithAuth`),
/// shared by the normal dispatch path and the pump's inline
/// path (`server.rs`): a decision can only arrive while a
/// navigate is awaiting, and the normal dispatch loop is not
/// running then (the M50 CDP pump shape). Sync: one map lookup
/// + one channel send. Answered from the pending table of the
/// session that holds the pause — a decision for a request
/// another session holds is `no such request` for this session
/// (no cross-resolve).
pub fn dispatch_network_decision(
    state: &Arc<ServerState>,
    session: &Option<String>,
    id: &Value,
    method: &str,
    params: &Value,
) -> Value {
    if method == "browsingContext.handleUserPrompt" {
        return match handle_user_prompt(state, params) {
            Ok(value) => success_response(id.clone(), value),
            Err(err) => err.to_response(id.clone()),
        };
    }
    match network_decision_inner(state, session, method, params) {
        Ok(value) => success_response(id.clone(), value),
        Err(err) => err.to_response(id.clone()),
    }
}

fn network_decision_inner(
    state: &Arc<ServerState>,
    session: &Option<String>,
    method: &str,
    params: &Value,
) -> Result<Value, BidiError> {
    let Some(session_id) = session.as_ref() else {
        return Err(BidiError::invalid_session_id());
    };
    if !state.sessions.contains(session_id) {
        return Err(BidiError::invalid_session_id());
    }
    let request_id = params
        .get("request")
        .and_then(|r| r.as_str())
        .ok_or_else(|| BidiError::invalid_argument(format!("{method} needs a string request id")))?;
    // Parse + validate the decision first (an `invalid
    // argument` beats an unknown id — same order as the CDP
    // `dispatch_fetch_action`); the pending lookup follows,
    // then the phase check (the pause's phase lives IN the
    // entry, so the check necessarily follows the lookup —
    // the spec checks containment before the phase too, so an
    // unknown id beats a phase mismatch here as well).
    let decision = match method {
        "network.continueRequest" => {
            let url = params
                .get("url")
                .and_then(|u| u.as_str())
                .map(|s| s.to_string());
            let method_override = params
                .get("method")
                .and_then(|m| m.as_str())
                .map(|s| s.to_string());
            let headers = parse_bidi_headers(params.get("headers"))?;
            let body = match params.get("body") {
                Some(body) => Some(decode_bidi_bytes(body)?),
                None => None,
            };
            if let Some(cookies) = params.get("cookies").and_then(|c| c.as_array()) {
                if !cookies.is_empty() {
                    return Err(BidiError::invalid_argument(
                        "network.continueRequest cookies overrides are not supported (the engine cannot apply cookie overrides to the fetch)",
                    ));
                }
            }
            InterceptDecision::Continue {
                url,
                method: method_override,
                headers,
                post_data: body,
            }
        }
        "network.continueResponse" => {
            let status = match params.get("statusCode") {
                Some(code) => {
                    let code = code.as_u64().ok_or_else(|| {
                        BidiError::invalid_argument(
                            "network.continueResponse statusCode must be a number",
                        )
                    })?;
                    if code == 0 || code > 999 {
                        return Err(BidiError::invalid_argument(format!(
                            "network.continueResponse statusCode out of range: {code}"
                        )));
                    }
                    Some(code as u16)
                }
                None => None,
            };
            // `reasonPhrase` is accepted and ignored: the engine
            // derives `statusText` from the code (same rule as
            // CDP `Fetch.fulfillRequest` / `provideResponse`).
            let _ = params.get("reasonPhrase");
            let headers = parse_bidi_headers(params.get("headers"))?;
            // `credentials` would carry auth credentials the
            // engine has no way to apply (no auth): any non-null
            // value is refused. `cookies` would append
            // `Set-Cookie` response headers (spec "update the
            // response" step 10) — but the engine's cookie jar
            // is fed by the client at receive time, not by the
            // pause layer, so a non-empty list is refused rather
            // than silently appended.
            if let Some(credentials) = params.get("credentials") {
                if !credentials.is_null() {
                    return Err(BidiError::invalid_argument(
                        "network.continueResponse credentials are not supported (the engine has no auth)",
                    ));
                }
            }
            if let Some(cookies) = params.get("cookies").and_then(|c| c.as_array()) {
                if !cookies.is_empty() {
                    return Err(BidiError::invalid_argument(
                        "network.continueResponse cookies are not supported (the engine cannot apply Set-Cookie overrides at the response pause)",
                    ));
                }
            }
            InterceptDecision::ContinueResponse { status, headers }
        }
        "network.continueWithAuth" => {
            // Spec §7.5.5.5: `action` is required — either
            // `provideCredentials` with `credentials`, or
            // `default` / `cancel` without. `credentials`
            // must be `{type: "password", username,
            // password}` (any other `type` is an honest
            // `invalid argument` — the engine picks the scheme
            // from the challenge: Digest first, Basic second).
            // `default` and `cancel` resume with the
            // 401 as received (neither sets credentials — the
            // spec's `default` branch has no credential-setting
            // step), so both map to the same decision: `None`.
            let action = params
                .get("action")
                .and_then(|a| a.as_str())
                .ok_or_else(|| {
                    BidiError::invalid_argument(
                        "network.continueWithAuth needs an action",
                    )
                })?;
            match action {
                "provideCredentials" => {
                    let credentials = params.get("credentials").ok_or_else(|| {
                        BidiError::invalid_argument(
                            "network.continueWithAuth provideCredentials needs credentials",
                        )
                    })?;
                    if credentials.get("type").and_then(|t| t.as_str()) != Some("password") {
                        return Err(BidiError::invalid_argument(
                            "network.continueWithAuth credentials.type must be \"password\"",
                        ));
                    }
                    let username = credentials
                        .get("username")
                        .and_then(|u| u.as_str())
                        .ok_or_else(|| {
                            BidiError::invalid_argument(
                                "network.continueWithAuth credentials need a username",
                            )
                        })?
                        .to_string();
                    let password = credentials
                        .get("password")
                        .and_then(|p| p.as_str())
                        .ok_or_else(|| {
                            BidiError::invalid_argument(
                                "network.continueWithAuth credentials need a password",
                            )
                        })?
                        .to_string();
                    InterceptDecision::ContinueWithAuth {
                        credentials: Some((username, password)),
                    }
                }
                "default" | "cancel" => {
                    if let Some(credentials) = params.get("credentials") {
                        if !credentials.is_null() {
                            return Err(BidiError::invalid_argument(
                                "network.continueWithAuth default/cancel takes no credentials",
                            ));
                        }
                    }
                    InterceptDecision::ContinueWithAuth { credentials: None }
                }
                other => {
                    return Err(BidiError::invalid_argument(format!(
                        "network.continueWithAuth unknown action {other:?}"
                    )));
                }
            }
        }
        "network.provideResponse" => {
            let status = params
                .get("statusCode")
                .and_then(|s| s.as_u64())
                .ok_or_else(|| {
                    BidiError::invalid_argument(
                        "network.provideResponse needs a statusCode",
                    )
                })?;
            if status == 0 || status > 999 {
                return Err(BidiError::invalid_argument(format!(
                    "network.provideResponse statusCode out of range: {status}"
                )));
            }
            // `reasonPhrase` is accepted and ignored: the engine
            // derives `statusText` from the code (same rule as
            // CDP `Fetch.fulfillRequest`).
            let _ = params.get("reasonPhrase");
            let headers = parse_bidi_headers(params.get("headers"))?.unwrap_or_default();
            let body = match params.get("body") {
                Some(body) => decode_bidi_bytes(body)?,
                None => vec![],
            };
            InterceptDecision::Fulfill {
                status: status as u16,
                headers,
                body,
            }
        }
        "network.failRequest" => InterceptDecision::Fail {
            // No error parameter exists in the spec — CDP
            // parity: Playwright/CDP `route.abort()` sends
            // `Fetch.failRequest` with `"Aborted"` →
            // `NetError::Aborted` → `net::ERR_ABORTED`.
            error_reason: "Aborted".to_string(),
        },
        _ => return Err(BidiError::unknown_method(method)),
    };
    // The phase check (M61, extended M64): `continueRequest`
    // only at the request phase, `continueResponse` only at
    // the response phase (spec "update the response" step 5
    // and `continueRequest` step 5 — both `invalid argument`),
    // `continueWithAuth` only at the auth phase (spec
    // §7.5.5.5 step 5). `provideResponse` / `failRequest` are
    // valid at either Request or Response — and never at Auth:
    // `failRequest` rejects `authRequired` EXPLICITLY (spec
    // §7.5.5.7 step 5), while `continueResponse` /
    // `provideResponse` at Auth are rejected by the same
    // phase-ownership rule (the spec's "update the response"
    // steps cannot fire there — the response already exists
    // and step 5 names `beforeRequestSent` alone — so the
    // rejection rests on the phase rule, not on a spec step;
    // recorded as a §5 deviation). A wrong-phase decision
    // does NOT consume the entry — the pause stays open for
    // the correct command.
    let phase = state
        .sessions
        .with_session(session_id, |s| {
            s.pending.get(request_id).map(|(_, phase, _)| *phase)
        })
        .flatten()
        .ok_or_else(no_such_resource)?;
    let actual = match phase {
        InterceptPhase::Request => "beforeRequestSent",
        InterceptPhase::Response => "responseStarted",
        InterceptPhase::Auth => "authRequired",
    };
    let required = match method {
        "network.continueRequest" => Some("beforeRequestSent"),
        "network.continueResponse" => Some("responseStarted"),
        "network.continueWithAuth" => Some("authRequired"),
        _ => None,
    };
    let phase_mismatch = match required {
        Some(required) => required != actual,
        // `provideResponse` / `failRequest` are valid at
        // Request and Response, never at Auth.
        None => actual == "authRequired",
    };
    if phase_mismatch {
        let message = match required {
            Some(required) => format!(
                "{method} is only valid at the {required} phase (this pause is at {actual})"
            ),
            None => format!("{method} is not valid at the authRequired phase"),
        };
        return Err(BidiError::invalid_argument(message));
    }
    let tx = state
        .sessions
        .with_session(session_id, |s| s.pending.remove(request_id))
        .flatten()
        .ok_or_else(no_such_resource)?;
    // M165 D3: the first decision sent wins — and the loser
    // is TOLD. A same-session second send cannot reach here
    // (the pending entry is gone, so this session errors
    // `noSuchIntercept` above); a cross-session second send
    // reaches here with the pause already claimed, and the
    // old `let _ =` swallowed it into a false `{}`. The
    // error names the interception id, matching the CDP
    // side's `INVALID_PARAMS` text.
    if !tx.2.send(decision) {
        return Err(BidiError::invalid_argument(format!(
            "Interception {request_id} already resolved"
        )));
    }
    Ok(json!({}))
}

/// Parse a BiDi header list: an array of `{name, value: {type:
/// "string" | "base64", value}}` (what Puppeteer's
/// `getBidiHeaders` sends). `None` (absent) is no override.
fn parse_bidi_headers(
    value: Option<&Value>,
) -> Result<Option<Vec<(String, String)>>, BidiError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let arr = value.as_array().ok_or_else(|| {
        BidiError::invalid_argument("headers must be an array of {name, value} entries")
    })?;
    let mut out = Vec::new();
    for entry in arr {
        let name = entry
            .get("name")
            .and_then(|n| n.as_str())
            .ok_or_else(|| BidiError::invalid_argument("header entries need a string name"))?;
        let val = entry
            .get("value")
            .ok_or_else(|| BidiError::invalid_argument("header entries need a value"))?;
        out.push((name.to_string(), decode_bidi_string(val)?));
    }
    Ok(Some(out))
}

/// Decode a BiDi `{type, value}` string: `"string"` is UTF-8
/// as-is, `"base64"` is decoded (lossy UTF-8 — headers are
/// strings in the engine).
fn decode_bidi_string(value: &Value) -> Result<String, BidiError> {
    let ty = value
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or("string");
    let s = value
        .get("value")
        .and_then(|v| v.as_str())
        .ok_or_else(|| BidiError::invalid_argument("BiDi string value needs a string value"))?;
    match ty {
        "string" => Ok(s.to_string()),
        "base64" => decode_base64(s)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .ok_or_else(|| BidiError::invalid_argument("BiDi string value is not valid base64")),
        other => Err(BidiError::invalid_argument(format!(
            "BiDi string value type must be 'string' or 'base64', got {other:?}"
        ))),
    }
}

/// Decode a BiDi `{type, value}` byte body: `"string"` is the
/// UTF-8 bytes, `"base64"` is decoded.
fn decode_bidi_bytes(value: &Value) -> Result<Vec<u8>, BidiError> {
    let ty = value
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or("string");
    let s = value
        .get("value")
        .and_then(|v| v.as_str())
        .ok_or_else(|| BidiError::invalid_argument("BiDi bytes value needs a string value"))?;
    match ty {
        "string" => Ok(s.as_bytes().to_vec()),
        "base64" => decode_base64(s)
            .ok_or_else(|| BidiError::invalid_argument("BiDi bytes value is not valid base64")),
        other => Err(BidiError::invalid_argument(format!(
            "BiDi bytes value type must be 'string' or 'base64', got {other:?}"
        ))),
    }
}

/// A response the server sends when a message has no usable `id`
/// (not an object, or no `method` string): `invalid argument`
/// with a JSON null id. Kept here so `run_connection` and the
/// tests share the one shape.
pub fn malformed_response() -> Value {
    error_response(
        Value::Null,
        crate::protocol::error_code::INVALID_ARGUMENT,
        "message is not a BiDi command object with a string method",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::ServerState;

    fn test_state() -> Arc<ServerState> {
        ServerState::test_state()
    }

    async fn new_session(state: &Arc<ServerState>) -> Option<String> {
        let mut session = None;
        let (resp, _) = dispatch(
            state,
            &mut session,
            json!(1),
            "session.new",
            &json!({"capabilities": {}}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        session
    }

    /// M202 H12: the blank page's context id is random, not
    /// "1" — fetch it from the actor like a real client.
    async fn blank_ctx(state: &Arc<ServerState>) -> String {
        state
            .actor
            .list_targets()
            .await
            .expect("actor alive")
            .into_iter()
            .find(|t| t.kind == "page")
            .expect("blank page target")
            .target_id
    }

    #[tokio::test]
    async fn unknown_method_is_an_error_not_a_success() {
        // M53: `browsingContext.locateNodes` used to be the
        // pinned unknown method — it is implemented now, so the
        // pin moved to a method that is still unbuilt.
        let state = test_state();
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "browsingContext.foo",
            &json!({}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "unknown method");
    }

    #[tokio::test]
    async fn locate_nodes_missing_context_is_invalid_argument() {
        let state = test_state();
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "browsingContext.locateNodes",
            &json!({}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
    }

    #[tokio::test]
    async fn locate_nodes_on_the_blank_page_returns_empty() {
        // The blank page has no elements: a css locate finds
        // nothing, honestly, through the real actor + engine.
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "browsingContext.locateNodes",
            &json!({
                "context": ctx1.clone(),
                "locator": { "type": "css", "value": { "value": "div" } },
            }),
        )
        .await;
        assert_eq!(resp["type"], "success", "locateNodes reply: {resp}");
        assert_eq!(resp["result"]["nodes"], json!([]));
    }

    #[tokio::test]
    async fn locate_nodes_accessibility_neither_field_is_invalid_selector() {
        // M164: `{}` is `invalid selector` at the engine,
        // mapped to the distinct wire code (not `invalid
        // argument`) — through the real dispatch path.
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "browsingContext.locateNodes",
            &json!({
                "context": ctx1.clone(),
                "locator": { "type": "accessibility", "value": {} },
            }),
        )
        .await;
        assert_eq!(resp["type"], "error", "locateNodes reply: {resp}");
        assert_eq!(resp["error"], "invalid selector");
        // And a role-only locate on the blank page succeeds
        // with an empty result (no elements to match).
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "browsingContext.locateNodes",
            &json!({
                "context": ctx1.clone(),
                "locator": { "type": "accessibility", "value": { "role": "button" } },
            }),
        )
        .await;
        assert_eq!(resp["type"], "success", "locateNodes reply: {resp}");
        assert_eq!(resp["result"]["nodes"], json!([]));
    }

    #[test]
    fn local_value_node_reference_shapes() {
        // A node without a handle resolves by sharedId.
        let arg = local_value_to_call_arg(
            &json!({ "type": "node", "sharedId": "shared-1-2" }),
        )
        .expect("node sharedId is a call argument");
        assert!(matches!(arg, CallArgument::NodeSharedId(s) if s == "shared-1-2"));
        // A node WITH a handle still resolves by sharedId
        // (M111: the handle names a wrapper in the originating
        // realm; the sharedId is the realm-independent identity
        // — the handle path is NOT equivalent anymore).
        let arg = local_value_to_call_arg(
            &json!({ "type": "node", "sharedId": "shared-1-2", "handle": "7" }),
        )
        .expect("node with handle is a call argument");
        assert!(matches!(arg, CallArgument::NodeSharedId(s) if s == "shared-1-2"));
        // A node with a handle but NO sharedId falls through to
        // the handle path (realm-scoped, like any object handle).
        let arg = local_value_to_call_arg(&json!({ "type": "node", "handle": "7" }))
            .expect("node with handle only is a call argument");
        assert!(matches!(arg, CallArgument::ObjectId(7)));
        // A node with neither is invalid argument, not a silent
        // undefined.
        assert!(local_value_to_call_arg(&json!({ "type": "node" })).is_err());
    }

    #[test]
    fn parse_bidi_locator_shapes() {
        let css = parse_bidi_locator(
            &json!({ "type": "css", "value": { "value": "div.a" } }),
        )
        .expect("css locator parses");
        assert!(matches!(css, BidiLocator::Css(s) if s == "div.a"));
        let inner = parse_bidi_locator(
            &json!({ "type": "innerText", "value": { "value": "Hi", "ignoreCase": true, "matchType": "partial", "maxDepth": 3 } }),
        )
        .expect("innerText locator parses");
        assert!(matches!(
            inner,
            BidiLocator::InnerText { ignore_case: true, match_type: InnerTextMatch::Partial, max_depth: Some(3), .. }
        ));
        let ctx = parse_bidi_locator(
            &json!({ "type": "context", "value": { "context": "9" } }),
        )
        .expect("context locator parses");
        assert!(matches!(ctx, BidiLocator::Context(s) if s == "9"));
        let unknown = parse_bidi_locator(
            &json!({ "type": "id", "value": { "value": "x" } }),
        )
        .expect("unknown locator type parses to Unknown");
        assert!(matches!(unknown, BidiLocator::Unknown(s) if s == "id"));
        // M164: the accessibility locator parses name/role,
        // and an empty value object parses too (the engine
        // answers `invalid selector` for it — parse is not
        // the place that rejects it).
        let ax = parse_bidi_locator(
            &json!({ "type": "accessibility", "value": { "role": "button", "name": "Save it" } }),
        )
        .expect("accessibility locator parses");
        assert!(matches!(
            ax,
            BidiLocator::Accessibility { name: Some(n), role: Some(r) }
                if n == "Save it" && r == "button"
        ));
        let ax_empty = parse_bidi_locator(&json!({ "type": "accessibility", "value": {} }))
            .expect("empty accessibility value parses");
        assert!(matches!(
            ax_empty,
            BidiLocator::Accessibility { name: None, role: None }
        ));
        // M164: a present-but-non-string field is `invalid
        // argument` at parse time — the old silent drop to
        // None could turn `{name: 5}` into a match-all.
        assert!(parse_bidi_locator(
            &json!({ "type": "accessibility", "value": { "name": 5, "role": "button" } })
        )
        .is_err());
        assert!(
            parse_bidi_locator(&json!({ "type": "accessibility", "value": { "role": 7 } }))
                .is_err()
        );
        assert!(parse_bidi_locator(&json!({ "type": "css" })).is_err());
        assert!(parse_bidi_locator(&json!({ "value": { "value": "div" } })).is_err());
    }

    #[tokio::test]
    async fn command_without_a_session_is_invalid_session_id() {
        let state = test_state();
        let mut session = None;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(1),
            "script.evaluate",
            &json!({}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid session id");
    }

    #[tokio::test]
    async fn session_end_clears_the_session() {
        let state = test_state();
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(&state, &mut session, json!(2), "session.end", &json!({})).await;
        assert_eq!(resp["type"], "success");
        assert!(session.is_none());
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "script.evaluate",
            &json!({}),
        )
        .await;
        assert_eq!(resp["error"], "invalid session id");
    }

    #[tokio::test]
    async fn get_tree_lists_the_blank_page() {
        let state = test_state();
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "browsingContext.getTree",
            &json!({}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        let contexts = resp["result"]["contexts"].as_array().unwrap();
        assert_eq!(contexts.len(), 1);
        assert_eq!(contexts[0]["url"], "about:blank");
        assert_eq!(contexts[0]["userContext"], "default");
        assert_eq!(contexts[0]["children"], json!([]));
    }

    #[tokio::test]
    async fn evaluate_mapping_covers_all_shapes() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let session = new_session(&state).await;
        // The blank page's context is "1".
        let eval = |expr: &str| {
            // Own the expression: the async block below must not
            // borrow the caller's `&str` (lifetime error).
            let expr = expr.to_owned();
            let state = state.clone();
            let ctx1 = ctx1.clone();
            let mut session = session.clone();
            async move {
                dispatch(
                    &state,
                    &mut session,
                    json!(2),
                    "script.evaluate",
                    &json!({"expression": expr, "target": {"context": ctx1.clone()}}),
                )
                .await
                .0
            }
        };
        let r = eval("1+1").await;
        assert_eq!(r["result"]["type"], "success");
        assert_eq!(r["result"]["result"], json!({"type": "number", "value": 2}));
        let r = eval("undefined").await;
        assert_eq!(r["result"]["result"], json!({"type": "undefined"}));
        let r = eval("null").await;
        assert_eq!(r["result"]["result"], json!({"type": "null"}));
        let r = eval("'s'").await;
        assert_eq!(r["result"]["result"], json!({"type": "string", "value": "s"}));
        let r = eval("Number.NaN").await;
        assert_eq!(
            r["result"]["result"],
            json!({"type": "number", "value": "NaN"})
        );
        let r = eval("({a:1})").await;
        assert_eq!(r["result"]["result"]["type"], "object");
        assert!(r["result"]["result"]["handle"].is_string());
        // A throw is a result, not a transport error.
        let r = eval("throw new Error('boom')").await;
        assert_eq!(r["result"]["type"], "exception");
        assert_eq!(r["result"]["exceptionDetails"]["text"], "Uncaught");
        assert_eq!(r["result"]["exceptionDetails"]["exception"]["type"], "error");
    }

    #[tokio::test]
    async fn subscribe_gates_log_events() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        // No subscription yet: console output produces no event.
        let (resp, events) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.evaluate",
            &json!({"expression": "console.log('hi')", "target": {"context": ctx1.clone()}}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        assert!(events.is_empty());
        // Subscribe to log: the same evaluation now emits one.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "session.subscribe",
            &json!({"events": ["log"]}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        let (_, events) = dispatch(
            &state,
            &mut session,
            json!(4),
            "script.evaluate",
            &json!({"expression": "console.log('hi')", "target": {"context": ctx1.clone()}}),
        )
        .await;
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].method, "log.entryAdded");
    }

    #[tokio::test]
    async fn create_navigate_close_round_trip() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "browsingContext.create",
            &json!({"type": "tab"}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        let ctx = resp["result"]["context"].as_str().unwrap().to_string();
        assert_ne!(ctx, ctx1); // a second tab, not the blank page
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "browsingContext.navigate",
            &json!({"context": ctx, "url": "about:blank"}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        assert_eq!(resp["result"]["url"], "about:blank");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(4),
            "browsingContext.close",
            &json!({"context": ctx}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        // Closing again is an honest error, not a silent {}.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(5),
            "browsingContext.close",
            &json!({"context": ctx}),
        )
        .await;
        assert_eq!(resp["error"], "no such browsing context");
    }

    #[tokio::test]
    async fn preload_script_is_real_and_removable() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.addPreloadScript",
            &json!({"functionDeclaration": "globalThis.__pre = 1;"}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        let script = resp["result"]["script"].as_str().unwrap().to_string();
        // The script really runs before page scripts.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "script.evaluate",
            &json!({"expression": "globalThis.__pre", "target": {"context": ctx1.clone()}}),
        )
        .await;
        // The blank page loaded BEFORE the preload was added, so
        // its global is still undefined — the script runs on the
        // NEXT load. Navigate, then it must be 1.
        assert_eq!(resp["result"]["result"], json!({"type": "undefined"}));
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(4),
            "browsingContext.navigate",
            &json!({"context": ctx1.clone(), "url": "about:blank"}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(5),
            "script.evaluate",
            &json!({"expression": "globalThis.__pre", "target": {"context": ctx1.clone()}}),
        )
        .await;
        assert_eq!(resp["result"]["result"], json!({"type": "number", "value": 1}));
        // Removing an unknown script is an error.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(6),
            "script.removePreloadScript",
            &json!({"script": "no-such-script"}),
        )
        .await;
        assert_eq!(resp["error"], "no such script");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(7),
            "script.removePreloadScript",
            &json!({"script": script}),
        )
        .await;
        assert_eq!(resp["type"], "success");
    }

    #[tokio::test]
    async fn preload_contexts_validation() {
        // M108: the `contexts` / `userContexts` / `sandbox` /
        // `arguments` validation rules of `script.addPreloadScript`.
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let add = async |state: &Arc<ServerState>,
                         session: &mut Option<String>,
                         params: Value| {
            dispatch(
                state,
                session,
                json!(2),
                "script.addPreloadScript",
                &params,
            )
            .await
            .0
        };
        // Unknown tab → no such browsing context.
        let resp = add(
            &state,
            &mut session,
            json!({"functionDeclaration": "1;", "contexts": ["999"]}),
        )
        .await;
        assert_eq!(resp["error"], "no such browsing context");
        // Non-string/non-numeric entry → invalid argument.
        let resp = add(
            &state,
            &mut session,
            json!({"functionDeclaration": "1;", "contexts": [true]}),
        )
        .await;
        assert_eq!(resp["error"], "invalid argument");
        // Empty list → invalid argument (CDDL `+` is 1-or-more).
        let resp = add(
            &state,
            &mut session,
            json!({"functionDeclaration": "1;", "contexts": []}),
        )
        .await;
        assert_eq!(resp["error"], "invalid argument");
        // Non-array → invalid argument.
        let resp = add(
            &state,
            &mut session,
            json!({"functionDeclaration": "1;", "contexts": ctx1.clone()}),
        )
        .await;
        assert_eq!(resp["error"], "invalid argument");
        // Both contexts + userContexts → invalid argument
        // (WD §7.6.4.1 step 1).
        let resp = add(
            &state,
            &mut session,
            json!({"functionDeclaration": "1;", "contexts": [ctx1.clone()], "userContexts": ["default"]}),
        )
        .await;
        assert_eq!(resp["error"], "invalid argument");
        // Same rule for the singular `userContext`.
        let resp = add(
            &state,
            &mut session,
            json!({"functionDeclaration": "1;", "contexts": [ctx1.clone()], "userContext": "default"}),
        )
        .await;
        assert_eq!(resp["error"], "invalid argument");
        // Unknown user context → no such user context
        // (WD §7.6.4.1 step 7).
        let resp = add(
            &state,
            &mut session,
            json!({"functionDeclaration": "1;", "userContexts": ["other"]}),
        )
        .await;
        assert_eq!(resp["error"], "no such user context");
        // A sandbox is ACCEPTED (M111 Tier 2 unlocks the
        // sandboxed preload scripts M108 left as `unsupported
        // operation`): the script registers and returns a
        // preload id. An EMPTY sandbox name is still `invalid
        // argument` (WD §5.1: an empty name is not a realm).
        let resp = add(
            &state,
            &mut session,
            json!({"functionDeclaration": "1;", "sandbox": "x"}),
        )
        .await;
        assert_eq!(resp["type"], "success", "sandboxed preload: {resp}");
        let resp = add(
            &state,
            &mut session,
            json!({"functionDeclaration": "1;", "sandbox": ""}),
        )
        .await;
        assert_eq!(resp["error"], "invalid argument");
        // M245: a non-channel argument is invalid argument;
        // one channel argument registers (gate covers it).
        let resp = add(
            &state,
            &mut session,
            json!({"functionDeclaration": "1;", "arguments": [{"type": "string", "value": "a"}]}),
        )
        .await;
        assert_eq!(resp["error"], "invalid argument");
        // Happy paths: a string id and the default user context
        // both register, and remove works. (A NUMERIC entry is
        // invalid argument — WD `contexts` is [+BrowsingContext],
        // string ids only; likewise a non-numeric string.)
        let resp = add(
            &state,
            &mut session,
            json!({"functionDeclaration": "1;", "contexts": [1]}),
        )
        .await;
        assert_eq!(resp["error"], "invalid argument");
        let resp = add(
            &state,
            &mut session,
            json!({"functionDeclaration": "1;", "contexts": ["abc"]}),
        )
        .await;
        assert_eq!(resp["error"], "invalid argument");
        let resp = add(
            &state,
            &mut session,
            json!({"functionDeclaration": "1;", "contexts": [ctx1.clone()]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "string context: {resp}");
        let script = resp["result"]["script"].as_str().unwrap().to_string();
        let resp = add(
            &state,
            &mut session,
            json!({"functionDeclaration": "1;", "userContexts": ["default"]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "default user context: {resp}");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "script.removePreloadScript",
            &json!({"script": script}),
        )
        .await;
        assert_eq!(resp["type"], "success");
    }

    #[tokio::test]
    async fn preload_bidi_arrow_is_invoked_on_next_load() {
        // M108 (B): a BiDi-registered arrow function is
        // EVALUATED and then CALLED on the next load, so
        // Puppeteer's `evaluateOnNewDocument` shape works.
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.addPreloadScript",
            &json!({"functionDeclaration": "() => { globalThis.__bidi = 42; }"}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "browsingContext.navigate",
            &json!({"context": ctx1.clone(), "url": "about:blank"}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(4),
            "script.evaluate",
            &json!({"expression": "globalThis.__bidi", "target": {"context": ctx1.clone()}}),
        )
        .await;
        assert_eq!(resp["result"]["result"], json!({"type": "number", "value": 42}));
    }

    #[tokio::test]
    async fn preload_contexts_scoping_is_real() {
        // M108 (A): a script scoped to context "1" runs on
        // "1"'s next load and never leaks to a second context.
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.addPreloadScript",
            &json!({"functionDeclaration": "globalThis.__scoped = 7;", "contexts": [ctx1.clone()]}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        // Second context, via the real create arm.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "browsingContext.create",
            &json!({"type": "tab"}),
        )
        .await;
        assert_eq!(resp["type"], "success", "create reply: {resp}");
        let ctx2 = resp["result"]["context"].as_str().unwrap().to_string();
        assert_ne!(ctx2, ctx1);
        for (id, ctx) in [(4, ctx1.as_str()), (5, ctx2.as_str())] {
            let (resp, _) = dispatch(
                &state,
                &mut session,
                json!(id),
                "browsingContext.navigate",
                &json!({"context": ctx, "url": "about:blank"}),
            )
            .await;
            assert_eq!(resp["type"], "success", "navigate {ctx}: {resp}");
        }
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(6),
            "script.evaluate",
            &json!({"expression": "globalThis.__scoped", "target": {"context": ctx1.clone()}}),
        )
        .await;
        assert_eq!(resp["result"]["result"], json!({"type": "number", "value": 7}));
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(7),
            "script.evaluate",
            &json!({"expression": "globalThis.__scoped", "target": {"context": ctx2}}),
        )
        .await;
        assert_eq!(resp["result"]["result"], json!({"type": "undefined"}));
    }

    #[tokio::test]
    async fn screenshot_is_png_only() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "browsingContext.captureScreenshot",
            &json!({"context": ctx1.clone(), "format": {"type": "image/jpeg"}}),
        )
        .await;
        assert_eq!(resp["error"], "unsupported operation");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "browsingContext.captureScreenshot",
            &json!({"context": ctx1.clone()}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        let data = resp["result"]["data"].as_str().unwrap();
        assert!(!data.is_empty());
        // PNG magic, base64: iVBORw0KGgo.
        assert!(data.starts_with("iVBORw0KGgo"));
    }

    #[tokio::test]
    async fn print_and_bypass_csp_m271() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "browsingContext.print",
            &json!({"context": ctx1.clone()}),
        )
        .await;
        assert_eq!(resp["type"], "success", "{resp}");
        let data = resp["result"]["data"].as_str().unwrap();
        // %PDF- magic, base64: JVBERi0.
        assert!(data.starts_with("JVBERi0"), "{data:.40}");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "browsingContext.print",
            &json!({"context": ctx1.clone(), "scale": 5}),
        )
        .await;
        assert_eq!(resp["error"], "invalid argument");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(4),
            "browsingContext.setBypassCSP",
            &json!({"context": ctx1.clone(), "bypass": true}),
        )
        .await;
        assert_eq!(resp["type"], "success", "{resp}");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(5),
            "browsingContext.setBypassCSP",
            &json!({"context": ctx1.clone(), "bypass": "yes"}),
        )
        .await;
        assert_eq!(resp["error"], "invalid argument");
    }

    #[tokio::test]
    async fn realms_list_the_blank_page_realm() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.getRealms",
            &json!({}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        let realms = resp["result"]["realms"].as_array().unwrap();
        assert_eq!(realms.len(), 1);
        assert_eq!(realms[0]["type"], "window");
        assert_eq!(realms[0]["context"], ctx1);
        assert_eq!(realms[0]["realm"], format!("realm-{ctx1}"));
    }

    // M107: `script.createRealm` — window sandbox realms.
    // A session subscribed to the `script` module, so
    // `realmCreated` events ride along with the command
    // responses.
    async fn script_subscribed_session(state: &Arc<ServerState>) -> Option<String> {
        let mut session = new_session(state).await;
        let (resp, _) = dispatch(
            state,
            &mut session,
            json!(2),
            "session.subscribe",
            &json!({"events": ["script"]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp:?}");
        session
    }

    #[tokio::test]
    async fn create_realm_window_sandbox_returns_realm_id() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = script_subscribed_session(&state).await;
        let (resp, events) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.createRealm",
            &json!({"type": "window", "context": ctx1.clone(), "sandbox": "s1"}),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp:?}");
        assert_eq!(resp["result"]["realm"], format!("realm-{ctx1}-1"));
        // First creation emits the realmCreated event (with
        // the sandbox field) along with the response.
        assert_eq!(events.len(), 1, "events: {events:?}");
        assert_eq!(events[0].method, "script.realmCreated");
        assert_eq!(events[0].params["realm"], format!("realm-{ctx1}-1"));
        assert_eq!(events[0].params["sandbox"], "s1");
        assert_eq!(events[0].params["type"], "window");
        assert_eq!(events[0].params["context"], ctx1);
    }

    #[tokio::test]
    async fn create_realm_duplicate_returns_same_id_without_event() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = script_subscribed_session(&state).await;
        let (first, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.createRealm",
            &json!({"type": "window", "context": ctx1.clone(), "sandbox": "s1"}),
        )
        .await;
        assert_eq!(first["result"]["realm"], format!("realm-{ctx1}-1"));
        // WD §5.1 get-or-create: a duplicate name returns the
        // existing realm — and no second realmCreated, the
        // realm already exists.
        let (second, events) = dispatch(
            &state,
            &mut session,
            json!(3),
            "script.createRealm",
            &json!({"type": "window", "context": ctx1.clone(), "sandbox": "s1"}),
        )
        .await;
        assert_eq!(second["type"], "success", "resp: {second:?}");
        assert_eq!(second["result"]["realm"], format!("realm-{ctx1}-1"));
        assert!(events.is_empty(), "events: {events:?}");
    }

    #[tokio::test]
    async fn create_realm_window_without_sandbox_is_invalid_argument() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.createRealm",
            &json!({"type": "window", "context": ctx1.clone()}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
    }

    #[tokio::test]
    async fn create_realm_empty_sandbox_is_invalid_argument() {
        // WD §5.1 step 1: an empty sandbox name is `invalid
        // argument`.
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.createRealm",
            &json!({"type": "window", "context": ctx1.clone(), "sandbox": ""}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
    }

    #[tokio::test]
    async fn create_realm_dedicated_worker_is_unsupported_operation() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.createRealm",
            &json!({"type": "dedicated-worker", "context": ctx1.clone()}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "unsupported operation");
    }

    #[tokio::test]
    async fn create_realm_unknown_context_is_no_such_browsing_context() {
        let state = test_state();
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.createRealm",
            &json!({"type": "window", "context": "999", "sandbox": "s1"}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "no such browsing context");
    }

    #[tokio::test]
    async fn get_realms_lists_sandboxes_with_sandbox_field() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        for (id, sandbox) in [(2, "s1"), (3, "s2")] {
            let (resp, _) = dispatch(
                &state,
                &mut session,
                json!(id),
                "script.createRealm",
                &json!({"type": "window", "context": ctx1.clone(), "sandbox": sandbox}),
            )
            .await;
            assert_eq!(resp["type"], "success", "resp: {resp:?}");
        }
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(4),
            "script.getRealms",
            &json!({"context": ctx1.clone()}),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp:?}");
        let realms = resp["result"]["realms"].as_array().unwrap();
        assert_eq!(realms.len(), 3, "realms: {realms:?}");
        // Default realm first, no `sandbox` field.
        assert_eq!(realms[0]["realm"], format!("realm-{ctx1}"));
        assert!(realms[0].get("sandbox").is_none());
        // Then the sandboxes, in registration order.
        assert_eq!(realms[1]["realm"], format!("realm-{ctx1}-1"));
        assert_eq!(realms[1]["sandbox"], "s1");
        assert_eq!(realms[2]["realm"], format!("realm-{ctx1}-2"));
        assert_eq!(realms[2]["sandbox"], "s2");
    }

    #[tokio::test]
    async fn learned_sandbox_evaluate_registers_and_emits_created() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = script_subscribed_session(&state).await;
        // First sight of the `(context, sandbox)` pair: the
        // evaluate works AND a realmCreated rides along.
        let (resp, events) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.evaluate",
            &json!({
                "expression": "1 + 1",
                "target": {"context": ctx1.clone(), "sandbox": "s2"},
            }),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp:?}");
        assert_eq!(resp["result"]["result"]["value"], 2);
        assert_eq!(events.len(), 1, "events: {events:?}");
        assert_eq!(events[0].method, "script.realmCreated");
        assert_eq!(events[0].params["realm"], format!("realm-{ctx1}-1"));
        assert_eq!(events[0].params["sandbox"], "s2");
        // Second evaluate with the same sandbox: no second
        // event — the realm already exists.
        let (resp, events) = dispatch(
            &state,
            &mut session,
            json!(3),
            "script.evaluate",
            &json!({
                "expression": "2 + 2",
                "target": {"context": ctx1.clone(), "sandbox": "s2"},
            }),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp:?}");
        assert_eq!(resp["result"]["result"]["value"], 4);
        assert!(events.is_empty(), "events: {events:?}");
    }

    #[tokio::test]
    async fn learned_sandbox_call_function_registers() {
        // Plan §4.3: the learned-sandbox realmCreated is
        // emitted for `script.callFunction` too, same as
        // evaluate — both go through the same target
        // resolution.
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = script_subscribed_session(&state).await;
        let (resp, events) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.callFunction",
            &json!({
                "functionDeclaration": "function() { return 7; }",
                "target": {"context": ctx1.clone(), "sandbox": "s3"},
                "awaitPromise": false,
            }),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp:?}");
        assert_eq!(resp["result"]["result"]["value"], 7);
        assert_eq!(events.len(), 1, "events: {events:?}");
        assert_eq!(events[0].method, "script.realmCreated");
        assert_eq!(events[0].params["sandbox"], "s3");
    }

    #[tokio::test]
    async fn realm_target_resolves_registered_sandbox() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (created, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.createRealm",
            &json!({"type": "window", "context": ctx1.clone(), "sandbox": "s1"}),
        )
        .await;
        assert_eq!(created["result"]["realm"], format!("realm-{ctx1}-1"));
        // The `realm-<tab>-<n>` id targets the tab.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "script.evaluate",
            &json!({
                "expression": "3 + 3",
                "target": {"realm": format!("realm-{ctx1}-1")},
            }),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp:?}");
        assert_eq!(resp["result"]["result"]["value"], 6);
    }

    #[tokio::test]
    async fn realm_target_unknown_n_is_invalid_argument() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.evaluate",
            &json!({
                "expression": "1",
                "target": {"realm": format!("realm-{ctx1}-99")},
            }),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
    }

    #[tokio::test]
    async fn contexts_recreated_emits_sandbox_pairs_after_default() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = script_subscribed_session(&state).await;
        let (created, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.createRealm",
            &json!({"type": "window", "context": ctx1.clone(), "sandbox": "s1"}),
        )
        .await;
        assert_eq!(created["result"]["realm"], format!("realm-{ctx1}-1"));
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::ContextsRecreated {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                url: "http://127.0.0.1:9/page".to_string(),
                loader_id: "loader-m204-1".to_string(),
            },
        );
        // Default pair first, then the sandbox pair. M204
        // A200-M18: ids ROTATE — destroyed names the old
        // document's realm, created the new one's.
        assert_eq!(events.len(), 4, "events: {events:?}");
        assert_eq!(events[0].method, "script.realmDestroyed");
        assert_eq!(events[0].params["realm"], format!("realm-{ctx1}"));
        assert_eq!(events[1].method, "script.realmCreated");
        assert_eq!(events[1].params["realm"], format!("realm-{ctx1}g1"));
        assert_eq!(events[1].params["origin"], "http://127.0.0.1:9");
        assert_eq!(events[2].method, "script.realmDestroyed");
        assert_eq!(events[2].params["realm"], format!("realm-{ctx1}-1"));
        assert_eq!(events[3].method, "script.realmCreated");
        assert_eq!(events[3].params["realm"], format!("realm-{ctx1}-2"));
        assert_eq!(events[3].params["sandbox"], "s1");
        assert_eq!(events[3].params["origin"], "http://127.0.0.1:9");
        assert_eq!(events[3].params["context"], ctx1);
    }

    // --- M155: userContext in every payload carrying a context ---

    #[tokio::test]
    async fn browsing_context_create_result_carries_default_user_context() {
        let state = test_state();
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "browsingContext.create",
            &json!({"type": "tab"}),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp:?}");
        assert_eq!(resp["result"]["userContext"], "default");
    }

    #[test]
    fn realm_info_for_window_carries_user_context() {
        // Named context: the exact string, not a hardcoded
        // "default" — the same discrimination the gate checks
        // live (a hardcoded value would fail the "wc1" asserts).
        let named = TargetInfo::page_in_context(
            1,
            "t".to_string(),
            "http://127.0.0.1:9/page".to_string(),
            true,
            "wc1",
        );
        let info = realm_info_for(&named, "realm-1", None);
        assert_eq!(info["userContext"], "wc1");
        assert_eq!(info["context"], "1");
        let sandboxed = realm_info_for(&named, "realm-1-1", Some("s1"));
        assert_eq!(sandboxed["userContext"], "wc1");
        assert_eq!(sandboxed["sandbox"], "s1");
        // Default context: "default", never absent.
        let def = TargetInfo::page(
            1,
            "t".to_string(),
            "http://127.0.0.1:9/page".to_string(),
            true,
        );
        assert_eq!(
            realm_info_for(&def, "realm-1", None)["userContext"],
            "default"
        );
    }

    #[test]
    fn realm_info_for_worker_carries_no_user_context() {
        // Live W3C BiDi text (§7.6.3.11, read 2026-11-30):
        // `DedicatedWorkerRealmInfo` has NO `userContext` field
        // — neither in the CDDL nor in the "get the realm info"
        // algorithm. Adding one would be a spec violation, not
        // a compat win.
        let owner = TargetInfo::page_in_context(
            1,
            "t".to_string(),
            "http://127.0.0.1:9/page".to_string(),
            true,
            "wc1",
        );
        let info = realm_info_for_worker(&owner, "realm-1-w", "realm-1");
        assert!(info.get("userContext").is_none(), "worker realm info: {info}");
        assert_eq!(info["context"], "1");
    }

    #[tokio::test]
    async fn navigation_started_converter_carries_named_user_context() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "session.subscribe",
            &json!({"events": ["browsingContext"]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp:?}");
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NavigationStarted {
                target_id: ctx1.parse().unwrap(),
                url: "http://127.0.0.1:9/page".to_string(),
                loader_id: "nav-1".to_string(),
                browser_context_id: "wc1".to_string(),
            },
        );
        assert_eq!(events.len(), 1, "events: {events:?}");
        assert_eq!(events[0].method, "browsingContext.navigationStarted");
        assert_eq!(events[0].params["userContext"], "wc1");
        assert_eq!(events[0].params["context"], ctx1);
    }

    #[tokio::test]
    async fn network_events_converter_carries_named_user_context() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let session = subscribed_session(&state).await;
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: ctx1.parse().unwrap(),
                events: synthetic_chain(),
                browser_context_id: "wc1".to_string(),
            },
        );
        assert!(!events.is_empty(), "chain emitted nothing");
        for ev in &events {
            assert_eq!(
                ev.params["userContext"], "wc1",
                "method {} carries the wrong context: {ev:?}",
                ev.method
            );
        }
    }

    #[tokio::test]
    async fn contexts_recreated_converter_carries_named_user_context() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = script_subscribed_session(&state).await;
        let (created, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.createRealm",
            &json!({"type": "window", "context": ctx1.clone(), "sandbox": "s1"}),
        )
        .await;
        assert_eq!(created["result"]["realm"], format!("realm-{ctx1}-1"));
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::ContextsRecreated {
                target_id: ctx1.parse().unwrap(),
                url: "http://127.0.0.1:9/page".to_string(),
                browser_context_id: "wc1".to_string(),
                loader_id: "loader-m204-2".to_string(),
            },
        );
        // Default pair first, then the sandbox pair (same shape
        // as `contexts_recreated_emits_sandbox_pairs_after_default`).
        assert_eq!(events.len(), 4, "events: {events:?}");
        for (i, ev) in events.iter().enumerate() {
            if ev.method == "script.realmCreated" {
                assert_eq!(ev.params["userContext"], "wc1", "event {i}: {ev:?}");
            } else {
                // realmDestroyed carries no context at all.
                assert!(ev.params.get("userContext").is_none(), "event {i}: {ev:?}");
            }
        }
    }

    #[tokio::test]
    async fn destroyed_drops_sandbox_registry() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = script_subscribed_session(&state).await;
        let (created, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "script.createRealm",
            &json!({"type": "window", "context": ctx1.clone(), "sandbox": "s1"}),
        )
        .await;
        assert_eq!(created["result"]["realm"], format!("realm-{ctx1}-1"));
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::Destroyed { target_id: ctx1.parse().unwrap() },
        );
        let destroyed: Vec<&Value> = events
            .iter()
            .filter(|e| e.method == "script.realmDestroyed")
            .map(|e| &e.params["realm"])
            .collect();
        assert_eq!(destroyed, vec![&json!(format!("realm-{ctx1}")), &json!(format!("realm-{ctx1}-1"))]);
        // The registry entries are gone: getRealms lists only
        // the default realm, and the sandbox id no longer
        // resolves.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "script.getRealms",
            &json!({"context": ctx1.clone()}),
        )
        .await;
        assert_eq!(resp["result"]["realms"].as_array().unwrap().len(), 1);
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(4),
            "script.evaluate",
            &json!({
                "expression": "1",
                "target": {"realm": format!("realm-{ctx1}-1")},
            }),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
    }

    // M42: `storage.setCookie` with `goog:url` and no `domain`
    // (what Puppeteer's `BrowserContext.setCookie({url, ...})`
    // sends) derives the domain from the URL host — host-only,
    // path = default-path of the url — instead of erroring.
    #[test]
    fn partial_cookie_goog_url_derives_domain() {
        let cookie = json!({
            "name": "seed",
            "value": {"type": "string", "value": "x"},
            "goog:url": "http://127.0.0.1:34969/",
        });
        let input = parse_bidi_partial_cookie(cookie.as_object().unwrap()).unwrap();
        assert_eq!(input.domain.as_deref(), Some("127.0.0.1"));
        assert!(input.host_only);
        assert_eq!(input.path, "/");
        assert!(!input.secure);
    }

    #[test]
    fn partial_cookie_goog_url_https_is_secure() {
        let cookie = json!({
            "name": "seed",
            "value": "x",
            "goog:url": "https://example.com/app/page",
        });
        let input = parse_bidi_partial_cookie(cookie.as_object().unwrap()).unwrap();
        assert_eq!(input.domain.as_deref(), Some("example.com"));
        assert!(input.host_only);
        assert_eq!(input.path, "/app/");
        assert!(input.secure);
    }

    #[test]
    fn partial_cookie_without_domain_or_url_is_an_error() {
        let cookie = json!({"name": "seed", "value": "x"});
        assert!(parse_bidi_partial_cookie(cookie.as_object().unwrap()).is_err());
    }

    #[test]
    fn partial_cookie_explicit_domain_wins_over_goog_url() {
        let cookie = json!({
            "name": "seed",
            "value": "x",
            "domain": ".example.com",
            "path": "/app",
            "goog:url": "http://other.test/",
        });
        let input = parse_bidi_partial_cookie(cookie.as_object().unwrap()).unwrap();
        assert_eq!(input.domain.as_deref(), Some("example.com"));
        assert!(!input.host_only);
        assert_eq!(input.path, "/app");
    }

    // M59: BiDi network conversion + `network.getData`.
    use veyra_engine_api::{NetworkEvent, NetworkKind};

    async fn subscribed_session(state: &Arc<ServerState>) -> Option<String> {
        let mut session = new_session(state).await;
        let (resp, _) = dispatch(
            state,
            &mut session,
            json!(2),
            "session.subscribe",
            &json!({"events": ["network"]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp:?}");
        session
    }

    /// A one-hop redirect chain in engine shape (the same
    /// values `record_document_ok` would emit for `/redir` →
    /// `/final`), plus a failed request.
    fn synthetic_chain() -> Vec<NetworkEvent> {
        let hop_response = json!({
            "url": "http://127.0.0.1:9/redir",
            "status": 302,
            "statusText": "Found",
            "headers": {"location": "/final", "content-type": "text/html"},
            "mimeType": "text/html",
            "fromDiskCache": false,
            "encodedDataLength": 0,
        });
        let final_response = json!({
            "url": "http://127.0.0.1:9/final",
            "status": 200,
            "statusText": "OK",
            "headers": {"content-type": "text/html; charset=utf-8"},
            "mimeType": "text/html",
            "fromDiskCache": false,
            "encodedDataLength": 11,
        });
        vec![
            NetworkEvent::RequestWillBeSent {
                request_id: "req-1".to_string(),
                loader_id: "loader-1".to_string(),
                document_url: "http://127.0.0.1:9/redir".to_string(),
                url: "http://127.0.0.1:9/redir".to_string(),
                method: "GET".to_string(),
                headers: vec![],
                request_body_len: 0,
                kind: NetworkKind::Document,
                redirect_response: None,
                redirect_count: 0,
                timestamp: 1794300000.5,
                wall_time: 1794300000.5,
            },
            NetworkEvent::ResponseReceived {
                request_id: "req-1".to_string(),
                loader_id: "loader-1".to_string(),
                kind: NetworkKind::Document,
                response: hop_response.clone(),
                redirect_count: 0,
                protocol: "http/1.1".to_string(),
                from_cache: false,
                timestamp: 1794300000.6,
            },
            NetworkEvent::RequestWillBeSent {
                request_id: "req-1".to_string(),
                loader_id: "loader-1".to_string(),
                document_url: "http://127.0.0.1:9/redir".to_string(),
                url: "http://127.0.0.1:9/final".to_string(),
                method: "GET".to_string(),
                headers: vec![],
                request_body_len: 0,
                kind: NetworkKind::Document,
                redirect_response: Some(hop_response),
                redirect_count: 1,
                timestamp: 1794300000.7,
                wall_time: 1794300000.7,
            },
            NetworkEvent::ResponseReceived {
                request_id: "req-1".to_string(),
                loader_id: "loader-1".to_string(),
                kind: NetworkKind::Document,
                response: final_response.clone(),
                redirect_count: 1,
                protocol: "http/1.1".to_string(),
                from_cache: false,
                timestamp: 1794300000.8,
            },
            NetworkEvent::LoadingFinished {
                request_id: "req-1".to_string(),
                encoded_data_length: 11,
                response: final_response,
                redirect_count: 1,
                protocol: "http/1.1".to_string(),
                from_cache: false,
                kind: NetworkKind::Document,
                timestamp: 1794300000.9,
            },
        ]
    }

    #[tokio::test]
    async fn network_events_convert_field_for_field() {
        let state = test_state();
        let session = subscribed_session(&state).await;
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: 7,
                browser_context_id: "default".to_string(),
                events: synthetic_chain(),
            },
        );
        assert_eq!(events.len(), 5, "events: {events:?}");
        assert_eq!(events[0].method, "network.beforeRequestSent");
        let p0 = &events[0].params;
        assert_eq!(p0["context"], "7");
        // Document requests carry their loader id as the
        // navigation id (the goto return value depends on it);
        // subresources stay null (asserted in the engine tests).
        assert_eq!(p0["navigation"], "req-1");
        assert_eq!(p0["redirectCount"], 0);
        assert_eq!(p0["request"]["request"], "req-1");
        assert_eq!(p0["request"]["url"], "http://127.0.0.1:9/redir");
        assert_eq!(p0["request"]["method"], "GET");
        assert_eq!(p0["request"]["headers"], json!([]));
        assert_eq!(p0["request"]["cookies"], json!([]));
        assert_eq!(p0["request"]["destination"], "document");
        assert_eq!(p0["request"]["initiatorType"], "other");
        assert_eq!(p0["request"]["bodySize"], 0);
        assert!(p0["request"]["timings"]["timeOrigin"].is_i64());
        assert_eq!(
            p0["request"]["timings"]["timeOrigin"].as_i64(),
            Some(1794300000500)
        );
        assert_eq!(p0["initiator"]["type"], "other");
        assert!(p0["timestamp"].is_i64());
        assert_eq!(p0["timestamp"].as_i64(), Some(1794300000500));
        assert_eq!(p0["isBlocked"], false);

        assert_eq!(events[1].method, "network.responseStarted");
        let p1 = &events[1].params;
        assert_eq!(p1["redirectCount"], 0);
        assert_eq!(p1["response"]["status"], 302);
        assert_eq!(p1["response"]["statusText"], "Found");
        assert_eq!(p1["response"]["protocol"], "http/1.1");
        assert_eq!(p1["response"]["fromCache"], false);
        assert_eq!(p1["response"]["mimeType"], "text/html");
        assert_eq!(p1["response"]["bytesReceived"], 0);
        // Headers are an ARRAY in BiDi (an object in CDP).
        assert!(p1["response"]["headers"].is_array());
        assert!(p1["response"]["headers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["name"] == "location" && h["value"] == "/final"));

        assert_eq!(events[2].method, "network.beforeRequestSent");
        assert_eq!(events[2].params["redirectCount"], 1);
        assert_eq!(
            events[2].params["request"]["url"],
            "http://127.0.0.1:9/final"
        );

        assert_eq!(events[3].method, "network.responseStarted");
        assert_eq!(events[3].params["redirectCount"], 1);
        assert_eq!(events[3].params["response"]["status"], 200);

        assert_eq!(events[4].method, "network.responseCompleted");
        assert_eq!(events[4].params["redirectCount"], 1);
        assert_eq!(events[4].params["response"]["status"], 200);
        assert_eq!(events[4].params["response"]["bytesReceived"], 11);

        // The routing index learned the request id.
        assert_eq!(
            state.network_targets.lock().unwrap().get("req-1"),
            Some(&7u64)
        );
    }

    #[tokio::test]
    async fn network_fetch_error_converts() {
        let state = test_state();
        let session = subscribed_session(&state).await;
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: 3,
                browser_context_id: "default".to_string(),
                events: vec![NetworkEvent::LoadingFailed {
                    request_id: "req-9".to_string(),
                    kind: NetworkKind::Document,
                    error_text: "net::ERR_CONNECTION_REFUSED".to_string(),
                    url: "http://127.0.0.1:1/".to_string(),
                    redirect_count: 0,
                    timestamp: 1794300001.0,
                }],
            },
        );
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].method, "network.fetchError");
        let p = &events[0].params;
        assert_eq!(p["context"], "3");
        assert_eq!(p["redirectCount"], 0);
        assert_eq!(p["request"]["url"], "http://127.0.0.1:1/");
        assert_eq!(p["errorText"], "net::ERR_CONNECTION_REFUSED");
        assert!(p["timestamp"].is_i64());
    }

    #[tokio::test]
    async fn network_events_unsubscribed_is_empty_but_routes() {
        let state = test_state();
        // A live session that never subscribed to `network`.
        let session = new_session(&state).await;
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: 5,
                browser_context_id: "default".to_string(),
                events: synthetic_chain(),
            },
        );
        assert!(events.is_empty());
        // …yet the routing index is still populated, so a later
        // `network.getData` on this connection can route.
        assert_eq!(
            state.network_targets.lock().unwrap().get("req-1"),
            Some(&5u64)
        );
    }

    #[tokio::test]
    async fn network_get_data_rejects_bad_params_and_unknown_ids() {
        let state = test_state();
        let mut session = new_session(&state).await;
        // Bad dataType.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(1),
            "network.getData",
            &json!({"dataType": "bogus", "request": "req-1"}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
        // Missing request id.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "network.getData",
            &json!({"dataType": "response"}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
        // M245: unknown id without a collector mark is the
        // spec's no-such-network-data (collector check first).
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "network.getData",
            &json!({"dataType": "response", "request": "req-nope"}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "no such network data");
        // M65: `dataType: "request"` now routes to the engine
        // like `"response"` does — a known id yields its
        // captured request body (empty bytes for a GET), never
        // this error. The error still fires here, but for a
        // different reason: the synthetic chain targets tab 7,
        // which does not exist in the test engine, so the
        // engine answers `unknown request id`.
        let _ = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: 7,
                browser_context_id: "default".to_string(),
                events: synthetic_chain(),
            },
        );
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(4),
            "network.getData",
            &json!({"dataType": "request", "request": "req-1"}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        // M245: no collector registered in this test, so the
        // spec collector model answers first.
        assert_eq!(resp["error"], "no such network data");
    }

    // --- M65: POST method + request bodies ----------------------

    /// A POST chain: RWS (method POST, 11-byte body) → RR → LF.
    fn synthetic_post_chain() -> Vec<NetworkEvent> {
        let response = json!({
            "url": "http://127.0.0.1:9/echo",
            "status": 200,
            "statusText": "OK",
            "headers": {"content-type": "application/json"},
            "mimeType": "application/json",
            "fromDiskCache": false,
            "encodedDataLength": 11,
        });
        vec![
            NetworkEvent::RequestWillBeSent {
                request_id: "req-post".to_string(),
                loader_id: "loader-1".to_string(),
                document_url: "http://127.0.0.1:9/doc".to_string(),
                url: "http://127.0.0.1:9/echo".to_string(),
                method: "POST".to_string(),
                headers: vec![],
                request_body_len: 11,
                kind: NetworkKind::Fetch,
                redirect_response: None,
                redirect_count: 0,
                timestamp: 1794300000.5,
                wall_time: 1794300000.5,
            },
            NetworkEvent::ResponseReceived {
                request_id: "req-post".to_string(),
                loader_id: "loader-1".to_string(),
                kind: NetworkKind::Fetch,
                response: response.clone(),
                redirect_count: 0,
                protocol: "http/1.1".to_string(),
                from_cache: false,
                timestamp: 1794300000.6,
            },
            NetworkEvent::LoadingFinished {
                request_id: "req-post".to_string(),
                encoded_data_length: 11,
                response,
                redirect_count: 0,
                protocol: "http/1.1".to_string(),
                from_cache: false,
                kind: NetworkKind::Fetch,
                timestamp: 1794300000.7,
            },
        ]
    }

    #[tokio::test]
    async fn rws_table_carries_post_method_and_body_size_to_response_events() {
        let state = test_state();
        let session = subscribed_session(&state).await;
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: 7,
                browser_context_id: "default".to_string(),
                events: synthetic_post_chain(),
            },
        );
        assert_eq!(events.len(), 3, "events: {events:?}");
        // The RWS carries the real method + body size (M59's
        // hardcoded "GET" / 0 is gone).
        assert_eq!(events[0].method, "network.beforeRequestSent");
        assert_eq!(events[0].params["request"]["method"], "POST");
        assert_eq!(events[0].params["request"]["bodySize"], 11);
        // The response events read the same values back from the
        // per-session table instead of hardcoding GET / 0.
        assert_eq!(events[1].method, "network.responseStarted");
        assert_eq!(events[1].params["request"]["method"], "POST");
        assert_eq!(events[1].params["request"]["bodySize"], 11);
        assert_eq!(events[2].method, "network.responseCompleted");
        assert_eq!(events[2].params["request"]["method"], "POST");
        assert_eq!(events[2].params["request"]["bodySize"], 11);
        // Completion drops the entry — the table is bounded by
        // in-flight requests.
        let entry = state
            .sessions
            .with_session(session.as_ref().unwrap(), |s| {
                s.request_methods.get("req-post").cloned()
            })
            .flatten();
        assert_eq!(entry, None);
    }

    #[tokio::test]
    async fn fetch_error_carries_post_method_and_drops_table_entry() {
        let state = test_state();
        let session = subscribed_session(&state).await;
        let rws = synthetic_post_chain().into_iter().next().unwrap();
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: 7,
                browser_context_id: "default".to_string(),
                events: vec![
                    rws,
                    NetworkEvent::LoadingFailed {
                        request_id: "req-post".to_string(),
                        kind: NetworkKind::Fetch,
                        error_text: "net::ERR_CONNECTION_REFUSED".to_string(),
                        url: "http://127.0.0.1:9/echo".to_string(),
                        redirect_count: 0,
                        timestamp: 1794300001.0,
                    },
                ],
            },
        );
        assert_eq!(events.len(), 2, "events: {events:?}");
        assert_eq!(events[1].method, "network.fetchError");
        assert_eq!(events[1].params["request"]["method"], "POST");
        assert_eq!(events[1].params["request"]["bodySize"], 11);
        let entry = state
            .sessions
            .with_session(session.as_ref().unwrap(), |s| {
                s.request_methods.get("req-post").cloned()
            })
            .flatten();
        assert_eq!(entry, None);
    }

    #[tokio::test]
    async fn blocked_response_started_carries_body_size_from_rws_table() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        subscribe_network(&state, &mut session).await;
        let _intercept = add_response_intercept_for_blank(&state, &mut session).await;
        // The RWS conversion populates the per-session table
        // (the event itself is HELD — the target is armed — so
        // nothing is emitted yet).
        let rws = synthetic_post_chain().into_iter().next().unwrap();
        let held_out = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                events: vec![rws],
            },
        );
        assert!(held_out.is_empty(), "armed RWS is held, not emitted");
        let (tx, _rx) = std::sync::mpsc::channel::<InterceptDecision>();
        let paused = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::ResponsePaused {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                interception_id: "intercept-1".to_string(),
                url: "http://127.0.0.1:9/echo".to_string(),
                method: "POST".to_string(),
                resource_type: "Fetch".to_string(),
                network_request_id: "req-post".to_string(),
                status: 200,
                headers: vec![("content-type".to_string(), "application/json".to_string())],
                from_cache: false,
                version: "http/1.1".to_string(),
                redirect_count: 0,
                body_len: 11,
                decision_tx: PauseDecision::new(tx),
            },
        );
        assert_eq!(paused.len(), 2, "held RWS + blocked responseStarted");
        assert_eq!(paused[0].method, "network.beforeRequestSent");
        assert_eq!(paused[0].params["request"]["bodySize"], 11);
        assert_eq!(paused[1].method, "network.responseStarted");
        assert_eq!(paused[1].params["isBlocked"], json!(true));
        assert_eq!(paused[1].params["request"]["method"], "POST");
        assert_eq!(paused[1].params["request"]["bodySize"], 11);
    }

    // ---- M60: BiDi network interception ----

    fn synthetic_rws(request_id: &str) -> Vec<NetworkEvent> {
        vec![NetworkEvent::RequestWillBeSent {
            request_id: request_id.to_string(),
            loader_id: "loader-1".to_string(),
            document_url: "http://127.0.0.1:9/doc".to_string(),
            url: "http://127.0.0.1:9/doc".to_string(),
            method: "GET".to_string(),
            headers: vec![],
            request_body_len: 0,
            kind: NetworkKind::Document,
            redirect_response: None,
            redirect_count: 0,
            timestamp: 1794300000.5,
            wall_time: 1794300000.5,
        }]
    }

    fn synthetic_response_started(request_id: &str) -> Vec<NetworkEvent> {
        vec![NetworkEvent::ResponseReceived {
            request_id: request_id.to_string(),
            loader_id: "loader-1".to_string(),
            kind: NetworkKind::Document,
            response: json!({
                "url": "http://127.0.0.1:9/doc",
                "status": 200,
                "statusText": "OK",
                "headers": {"content-type": "text/html"},
                "mimeType": "text/html",
                "fromDiskCache": false,
                "encodedDataLength": 11,
            }),
            redirect_count: 0,
            protocol: "http/1.1".to_string(),
            from_cache: false,
            timestamp: 1794300000.6,
        }]
    }

    async fn subscribe_network(state: &Arc<ServerState>, session: &mut Option<String>) {
        let (resp, _) = dispatch(
            state,
            session,
            json!(1),
            "session.subscribe",
            &json!({"events": ["network"]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "subscribe reply: {resp}");
    }

    async fn add_intercept_for_blank(
        state: &Arc<ServerState>,
        session: &mut Option<String>,
    ) -> String {
        let ctx1 = blank_ctx(state).await;
        let (resp, _) = dispatch(
            state,
            session,
            json!(1),
            "network.addIntercept",
            &json!({"phases": ["beforeRequestSent"], "contexts": [ctx1.clone()]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "addIntercept reply: {resp}");
        let id = resp["result"]["intercept"]
            .as_str()
            .expect("intercept id")
            .to_string();
        assert!(id.starts_with("intercept-"), "intercept id shape: {id}");
        id
    }

    #[test]
    fn decode_bidi_string_and_bytes() {
        // `string` is UTF-8 as-is; `base64` decodes.
        assert_eq!(
            decode_bidi_string(&json!({"type": "string", "value": "hello"})).unwrap(),
            "hello"
        );
        assert_eq!(
            decode_bidi_string(&json!({"type": "base64", "value": "aGVsbG8="})).unwrap(),
            "hello"
        );
        assert_eq!(
            decode_bidi_bytes(&json!({"type": "string", "value": "hello"})).unwrap(),
            b"hello".to_vec()
        );
        assert_eq!(
            decode_bidi_bytes(&json!({"type": "base64", "value": "aGVsbG8="})).unwrap(),
            b"hello".to_vec()
        );
        // Malformed base64 is an error, never a silent empty.
        assert!(decode_bidi_string(&json!({"type": "base64", "value": "!!!"})).is_err());
        assert!(decode_bidi_bytes(&json!({"type": "base64", "value": "!!!"})).is_err());
        // Unknown type is an error.
        assert!(decode_bidi_string(&json!({"type": "binary", "value": "aGk="})).is_err());
    }

    #[test]
    fn parse_bidi_headers_shapes() {
        let headers = parse_bidi_headers(Some(&json!([
            {"name": "x-a", "value": {"type": "string", "value": "1"}},
            {"name": "x-b", "value": {"type": "base64", "value": "aGk="}},
        ])))
        .unwrap()
        .unwrap();
        assert_eq!(
            headers,
            vec![
                ("x-a".to_string(), "1".to_string()),
                ("x-b".to_string(), "hi".to_string()),
            ]
        );
        assert_eq!(parse_bidi_headers(None).unwrap(), None);
        assert!(parse_bidi_headers(Some(&json!({"name": "x"}))).is_err());
        assert!(parse_bidi_headers(Some(&json!([{"value": {"type": "string", "value": "1"}}]))).is_err());
    }

    #[tokio::test]
    async fn add_intercept_validation() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        // Missing phases.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(1),
            "network.addIntercept",
            &json!({}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
        // Empty phases.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "network.addIntercept",
            &json!({"phases": []}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
        // M64: `authRequired` is accepted now — alone, and
        // mixed with `beforeRequestSent` on one intercept
        // (same promotion as M61's `responseStarted` above:
        // the milestone promotes the phase, so the old
        // rejection assertion is replaced, not deleted).
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "network.addIntercept",
            &json!({"phases": ["authRequired"], "contexts": [ctx1.clone()]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "addIntercept reply: {resp}");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(4),
            "network.addIntercept",
            &json!({"phases": ["beforeRequestSent", "authRequired"], "contexts": [ctx1.clone()]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "addIntercept reply: {resp}");
        // M61: `responseStarted` is accepted now — alone, and
        // mixed with `beforeRequestSent` on one intercept.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(5),
            "network.addIntercept",
            &json!({"phases": ["responseStarted"], "contexts": [ctx1.clone()]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "addIntercept reply: {resp}");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(6),
            "network.addIntercept",
            &json!({"phases": ["beforeRequestSent", "responseStarted"], "contexts": [ctx1.clone()]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "addIntercept reply: {resp}");
        // Non-empty urlPatterns: honest error (structured BiDi
        // patterns, not CDP globs).
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(7),
            "network.addIntercept",
            &json!({"phases": ["beforeRequestSent"], "urlPatterns": [{"type": "string", "pattern": "**"}]}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
        // Unknown context.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(8),
            "network.addIntercept",
            &json!({"phases": ["beforeRequestSent"], "contexts": ["99999"]}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "no such browsing context");
        // Valid: contexts given, and contexts absent (all live
        // targets) both succeed.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(9),
            "network.addIntercept",
            &json!({"phases": ["beforeRequestSent"], "contexts": [ctx1.clone()]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "addIntercept reply: {resp}");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(10),
            "network.addIntercept",
            &json!({"phases": ["beforeRequestSent"]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "addIntercept reply: {resp}");
        assert_ne!(
            resp["result"]["intercept"], json!(null),
            "second intercept gets its own id"
        );
    }

    #[tokio::test]
    async fn set_cache_behavior_validation_and_flag_flip() {
        // M62: `network.setCacheBehavior {cacheBehavior,
        // contexts?}` → `{}`. Validation first, then the flag
        // itself flips on the engine (asserted through the
        // read-only actor path added for this test — there was
        // no read path before, see deviation (a)).
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        // Missing cacheBehavior.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(1),
            "network.setCacheBehavior",
            &json!({}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
        // Non-string cacheBehavior.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "network.setCacheBehavior",
            &json!({"cacheBehavior": true}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
        // Bad value: only "default" | "bypass" exist.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "network.setCacheBehavior",
            &json!({"cacheBehavior": "off"}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
        // Non-array contexts.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(4),
            "network.setCacheBehavior",
            &json!({"cacheBehavior": "bypass", "contexts": ctx1.clone()}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
        // Unknown context.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(5),
            "network.setCacheBehavior",
            &json!({"cacheBehavior": "bypass", "contexts": ["99999"]}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "no such browsing context");
        // Blank tab 1 starts cache-enabled.
        assert_eq!(state.actor.is_cache_disabled(ctx1.parse().unwrap()).await, Some(false));
        // "bypass" on context "1" sets the flag; reply is {}.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(6),
            "network.setCacheBehavior",
            &json!({"cacheBehavior": "bypass", "contexts": [ctx1.clone()]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "setCacheBehavior reply: {resp}");
        assert_eq!(resp["result"], json!({}));
        assert_eq!(state.actor.is_cache_disabled(ctx1.parse().unwrap()).await, Some(true));
        // "default" on the same context clears it.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(7),
            "network.setCacheBehavior",
            &json!({"cacheBehavior": "default", "contexts": [ctx1.clone()]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "setCacheBehavior reply: {resp}");
        assert_eq!(state.actor.is_cache_disabled(ctx1.parse().unwrap()).await, Some(false));
        // Absent contexts = all live targets (only tab 1 here).
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(8),
            "network.setCacheBehavior",
            &json!({"cacheBehavior": "bypass"}),
        )
        .await;
        assert_eq!(resp["type"], "success", "setCacheBehavior reply: {resp}");
        assert_eq!(state.actor.is_cache_disabled(ctx1.parse().unwrap()).await, Some(true));
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(9),
            "network.setCacheBehavior",
            &json!({"cacheBehavior": "default"}),
        )
        .await;
        assert_eq!(resp["type"], "success", "setCacheBehavior reply: {resp}");
        assert_eq!(state.actor.is_cache_disabled(ctx1.parse().unwrap()).await, Some(false));
    }

    #[tokio::test]
    async fn set_cache_disabled_is_not_a_bidi_command() {
        // M62 §1: the W3C BiDi spec has NO
        // `network.setCacheDisabled` (zero occurrences in the
        // WD text; the NetworkCommand CDDL lists only
        // SetCacheBehavior) — it is a CDP-only name, so it
        // stays `unknown method` honestly. Pin it so a future
        // "helpful" alias cannot sneak in.
        let state = test_state();
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(1),
            "network.setCacheDisabled",
            &json!({"cacheDisabled": true}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "unknown method");
    }

    #[tokio::test]
    async fn remove_intercept_unknown_then_known() {
        let state = test_state();
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(1),
            "network.removeIntercept",
            &json!({"intercept": "intercept-999"}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "no such intercept");
        let id = add_intercept_for_blank(&state, &mut session).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "network.removeIntercept",
            &json!({"intercept": id}),
        )
        .await;
        assert_eq!(resp["type"], "success", "removeIntercept reply: {resp}");
        // Removing it again is the same unknown-id error.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "network.removeIntercept",
            &json!({"intercept": id}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "no such intercept");
    }

    #[tokio::test]
    async fn decision_commands_against_empty_pending() {
        let state = test_state();
        let mut session = new_session(&state).await;
        // Unknown request id on all four: `no such request`
        // with the exact message Puppeteer maps.
        for (i, method) in [
            (1, "network.continueRequest"),
            (2, "network.provideResponse"),
            (3, "network.failRequest"),
            (4, "network.continueResponse"),
        ] {
            let mut params = json!({"request": "req-nope"});
            if method == "network.provideResponse" {
                params["statusCode"] = json!(200);
            }
            let (resp, _) = dispatch(&state, &mut session, json!(i), method, &params).await;
            assert_eq!(resp["type"], "error", "{method} reply: {resp}");
            assert_eq!(resp["error"], "no such request");
            assert_eq!(
                resp["message"], "No resource with given identifier found"
            );
        }
        // Validation beats the unknown id (same order as CDP).
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(5),
            "network.continueRequest",
            &json!({"request": "req-nope", "headers": [{"name": "x", "value": {"type": "base64", "value": "!!!"}}]}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(6),
            "network.continueRequest",
            &json!({"request": "req-nope", "cookies": [{"name": "c", "value": {"type": "string", "value": "1"}}]}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
        // provideResponse: statusCode required and in range.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(7),
            "network.provideResponse",
            &json!({"request": "req-nope"}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(8),
            "network.provideResponse",
            &json!({"request": "req-nope", "statusCode": 0}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(9),
            "network.provideResponse",
            &json!({"request": "req-nope", "statusCode": 1000}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
        // Missing request id.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(10),
            "network.failRequest",
            &json!({}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "invalid argument");
        // M61: continueResponse validation (beats the unknown
        // id, same order as the rest): statusCode range and
        // type, non-empty credentials, non-empty cookies.
        for (i, params) in [
            (11, json!({"request": "req-nope", "statusCode": 0})),
            (12, json!({"request": "req-nope", "statusCode": 1000})),
            (13, json!({"request": "req-nope", "statusCode": "200"})),
            (
                14,
                json!({"request": "req-nope", "credentials": {"type": "password", "username": "u", "password": "p"}}),
            ),
            (
                15,
                json!({"request": "req-nope", "cookies": [{"name": "c", "value": {"type": "string", "value": "1"}}]}),
            ),
            (16, json!({"statusCode": 200})),
        ] {
            let (resp, _) = dispatch(
                &state,
                &mut session,
                json!(i),
                "network.continueResponse",
                &params,
            )
            .await;
            assert_eq!(resp["type"], "error", "continueResponse {params}: {resp}");
            assert_eq!(resp["error"], "invalid argument");
        }
    }

    #[tokio::test]
    async fn add_intercept_arms_target_and_remove_disarms() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let id = add_intercept_for_blank(&state, &mut session).await;
        let armed = state
            .sessions
            .with_session(session.as_ref().unwrap(), |s| {
                s.armed_targets.contains(&ctx1.parse().unwrap())
            })
            .unwrap_or(false);
        assert!(armed, "target 1 armed after addIntercept");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "network.removeIntercept",
            &json!({"intercept": id}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        let armed = state
            .sessions
            .with_session(session.as_ref().unwrap(), |s| {
                s.armed_targets.contains(&ctx1.parse().unwrap())
            })
            .unwrap_or(false);
        assert!(!armed, "target 1 disarmed after removeIntercept");
    }

    #[tokio::test]
    async fn hold_and_replace_blocked_event() {
        // The §2.1 proof at unit level: one RWS + one pause =
        // exactly ONE `beforeRequestSent`, blocked, carrying
        // the intercept id — never two.
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        subscribe_network(&state, &mut session).await;
        let intercept = add_intercept_for_blank(&state, &mut session).await;
        // The RWS is HELD (not emitted) while armed.
        let held = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                events: synthetic_rws("req-1"),
            },
        );
        assert!(held.is_empty(), "RWS is held, not emitted: {held:?}");
        // The pause releases it as the ONE blocked event.
        let (tx, _rx) = std::sync::mpsc::channel::<InterceptDecision>();
        let paused = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::FetchPaused {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                interception_id: "intercept-1".to_string(),
                url: "http://127.0.0.1:9/doc".to_string(),
                method: "GET".to_string(),
                headers: vec![],
                resource_type: "Document".to_string(),
                network_request_id: "req-1".to_string(),
                decision_tx: PauseDecision::new(tx),
            },
        );
        assert_eq!(paused.len(), 1, "exactly one blocked event");
        assert_eq!(paused[0].method, "network.beforeRequestSent");
        assert_eq!(paused[0].params["isBlocked"], json!(true));
        assert_eq!(paused[0].params["intercepts"], json!([intercept]));
        // The decision answers from the pending table.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "network.continueRequest",
            &json!({"request": "req-1"}),
        )
        .await;
        assert_eq!(resp["type"], "success", "continueRequest reply: {resp}");
        // A second decision for the same id is unknown now.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "network.continueRequest",
            &json!({"request": "req-1"}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "no such request");
        // The response arrives WITHOUT a second RWS (the
        // blocked event already carried it).
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                events: synthetic_response_started("req-1"),
            },
        );
        assert_eq!(events.len(), 1, "no duplicate RWS on response");
        assert_eq!(events[0].method, "network.responseStarted");
    }

    #[tokio::test]
    async fn never_paused_request_flushes_held_event() {
        // A held RWS with no pause following (a `data:` URL,
        // an ineligible subresource, a memory-served
        // traversal) flushes unblocked on the first response
        // event — before the response itself.
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        subscribe_network(&state, &mut session).await;
        let _intercept = add_intercept_for_blank(&state, &mut session).await;
        let held = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                events: synthetic_rws("req-1"),
            },
        );
        assert!(held.is_empty());
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                events: synthetic_response_started("req-1"),
            },
        );
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].method, "network.beforeRequestSent");
        assert_eq!(events[0].params["isBlocked"], json!(false));
        assert_eq!(events[1].method, "network.responseStarted");
    }

    #[tokio::test]
    async fn blocked_event_sent_without_subscription() {
        // Deviation from plan §2.4 (recorded in the eval): the
        // blocked event is a must-deliver control message — it
        // goes out even when the session never subscribed to
        // `network`, or the engine thread would block until
        // session end with no one able to answer.
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let _intercept = add_intercept_for_blank(&state, &mut session).await;
        let held = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                events: synthetic_rws("req-1"),
            },
        );
        assert!(held.is_empty());
        let (tx, _rx) = std::sync::mpsc::channel::<InterceptDecision>();
        let paused = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::FetchPaused {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                interception_id: "intercept-1".to_string(),
                url: "http://127.0.0.1:9/doc".to_string(),
                method: "GET".to_string(),
                headers: vec![],
                resource_type: "Document".to_string(),
                network_request_id: "req-1".to_string(),
                decision_tx: PauseDecision::new(tx),
            },
        );
        assert_eq!(paused.len(), 1, "blocked event sent unsubscribed");
        assert_eq!(paused[0].params["isBlocked"], json!(true));
    }

    #[tokio::test]
    async fn session_end_fails_open() {
        // `session.end` resolves every pending pause to
        // Continue, disarms every armed target, and returns
        // the held events unblocked as dispatch events.
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        subscribe_network(&state, &mut session).await;
        let _intercept = add_intercept_for_blank(&state, &mut session).await;
        let held = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                events: synthetic_rws("req-1"),
            },
        );
        assert!(held.is_empty());
        let (tx, rx) = std::sync::mpsc::channel::<InterceptDecision>();
        state.sessions.with_session(session.as_ref().unwrap(), |s| {
            s.pending.insert(
                "req-1".to_string(),
                (1, InterceptPhase::Request, PauseDecision::new(tx)),
            );
        });
        let (resp, events) = dispatch(
            &state,
            &mut session,
            json!(9),
            "session.end",
            &json!({}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        assert!(session.is_none(), "session cleared by session.end");
        assert_eq!(events.len(), 1, "held event flushed on session.end");
        assert_eq!(events[0].method, "network.beforeRequestSent");
        assert_eq!(events[0].params["isBlocked"], json!(false));
        assert!(
            matches!(
                rx.try_recv(),
                Ok(InterceptDecision::Continue {
                    url: None,
                    method: None,
                    headers: None,
                    post_data: None,
                })
            ),
            "pending pause resolved to Continue"
        );
        let armed = state.sessions.contains(session.as_deref().unwrap_or(""));
        assert!(!armed, "session gone after session.end");
    }

    // --- M61: response-phase interception -------------------------

    fn response_paused_event(
        request_id: &str,
        tx: std::sync::mpsc::Sender<InterceptDecision>,
        target_id: u64,
    ) -> TargetEvent {
        TargetEvent::ResponsePaused {
            target_id,
            browser_context_id: "default".to_string(),
            interception_id: "intercept-1".to_string(),
            url: "http://127.0.0.1:9/doc".to_string(),
            method: "GET".to_string(),
            resource_type: "Document".to_string(),
            network_request_id: request_id.to_string(),
            status: 200,
            headers: vec![("content-type".to_string(), "text/html".to_string())],
            from_cache: false,
            version: "http/1.1".to_string(),
            redirect_count: 0,
            body_len: 11,
            decision_tx: PauseDecision::new(tx),
        }
    }

    async fn add_response_intercept_for_blank(
        state: &Arc<ServerState>,
        session: &mut Option<String>,
    ) -> String {
        let ctx1 = blank_ctx(state).await;
        let (resp, _) = dispatch(
            state,
            session,
            json!(1),
            "network.addIntercept",
            &json!({"phases": ["responseStarted"], "contexts": [ctx1.clone()]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "addIntercept reply: {resp}");
        resp["result"]["intercept"]
            .as_str()
            .expect("intercept id")
            .to_string()
    }

    /// M64: a 401 pause for a document behind Basic auth.
    fn auth_paused_event(
        request_id: &str,
        tx: std::sync::mpsc::Sender<InterceptDecision>,
        target_id: u64,
    ) -> TargetEvent {
        TargetEvent::AuthPaused {
            target_id,
            browser_context_id: "default".to_string(),
            interception_id: "intercept-1".to_string(),
            url: "http://127.0.0.1:9/basic".to_string(),
            method: "GET".to_string(),
            resource_type: "Document".to_string(),
            network_request_id: request_id.to_string(),
            status: 401,
            headers: vec![
                ("content-type".to_string(), "text/html".to_string()),
                (
                    "www-authenticate".to_string(),
                    "Basic realm=\"Veyra\"".to_string(),
                ),
            ],
            challenges: vec![("Basic".to_string(), "Veyra".to_string())],
            from_cache: false,
            version: "http/1.1".to_string(),
            redirect_count: 0,
            body_len: 11,
            decision_tx: PauseDecision::new(tx),
        }
    }

    async fn add_auth_intercept_for_blank(
        state: &Arc<ServerState>,
        session: &mut Option<String>,
    ) -> String {
        let ctx1 = blank_ctx(state).await;
        let (resp, _) = dispatch(
            state,
            session,
            json!(1),
            "network.addIntercept",
            &json!({"phases": ["authRequired"], "contexts": [ctx1.clone()]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "addIntercept reply: {resp}");
        resp["result"]["intercept"]
            .as_str()
            .expect("intercept id")
            .to_string()
    }

    #[tokio::test]
    async fn auth_pause_converts_to_blocked_auth_required() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        subscribe_network(&state, &mut session).await;
        let intercept = add_auth_intercept_for_blank(&state, &mut session).await;
        let (tx, _rx) = std::sync::mpsc::channel::<InterceptDecision>();
        let paused =
            target_event_to_bidi_events(&state, &session, &auth_paused_event("req-1", tx, ctx1.parse().unwrap()));
        assert_eq!(paused.len(), 1, "exactly one blocked event");
        let ev = &paused[0];
        assert_eq!(ev.method, "network.authRequired");
        assert_eq!(ev.params["isBlocked"], json!(true));
        assert_eq!(ev.params["intercepts"], json!([intercept]));
        assert_eq!(ev.params["context"], json!(ctx1));
        assert_eq!(
            ev.params["navigation"],
            json!("req-1"),
            "a document request is its own navigation"
        );
        assert_eq!(ev.params["redirectCount"], json!(0));
        assert_eq!(ev.params["request"]["request"], json!("req-1"));
        assert_eq!(
            ev.params["request"]["url"],
            json!("http://127.0.0.1:9/basic")
        );
        assert_eq!(ev.params["response"]["status"], json!(401));
        assert_eq!(ev.params["response"]["statusText"], json!("Unauthorized"));
        assert_eq!(ev.params["response"]["protocol"], json!("http/1.1"));
        assert_eq!(ev.params["response"]["fromCache"], json!(false));
        assert_eq!(ev.params["response"]["mimeType"], json!("text/html"));
        assert_eq!(ev.params["response"]["bytesReceived"], json!(11));
        assert_eq!(
            ev.params["response"]["authChallenges"],
            json!([{"scheme": "Basic", "realm": "Veyra"}])
        );
        assert_eq!(
            ev.params["response"]["headers"],
            json!([
                {"name": "content-type", "value": "text/html"},
                {"name": "www-authenticate", "value": "Basic realm=\"Veyra\""},
            ])
        );
        // The pause is recorded pending at the auth phase.
        let phase = state
            .sessions
            .with_session(session.as_ref().unwrap(), |s| {
                s.pending.get("req-1").map(|(_, phase, _)| *phase)
            })
            .flatten();
        assert_eq!(phase, Some(InterceptPhase::Auth));
    }

    #[tokio::test]
    async fn auth_pause_flushes_held_rws_first() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let _intercept = add_auth_intercept_for_blank(&state, &mut session).await;
        // An auth-only intercept arms the hook — and it HOLDS
        // the RWS (same M61 rule as the response phase: the
        // driver creates the Request from the RWS, so a blocked
        // `authRequired` without a preceding RWS is unroutable).
        subscribe_network(&state, &mut session).await;
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                events: synthetic_rws("req-1"),
            },
        );
        assert!(events.is_empty(), "RWS held while armed: {events:?}");
        // The auth pause flushes it FIRST, then the blocked
        // event — in order, in one batch.
        let (tx, _rx) = std::sync::mpsc::channel::<InterceptDecision>();
        let paused =
            target_event_to_bidi_events(&state, &session, &auth_paused_event("req-1", tx, ctx1.parse().unwrap()));
        assert_eq!(paused.len(), 2, "held RWS + blocked authRequired");
        assert_eq!(paused[0].method, "network.beforeRequestSent");
        assert_eq!(paused[0].params["isBlocked"], json!(false));
        assert_eq!(paused[1].method, "network.authRequired");
        assert_eq!(paused[1].params["isBlocked"], json!(true));
    }

    #[tokio::test]
    async fn auth_pause_no_match_auto_continues() {
        // No intercept at all: the pause auto-continues and
        // emits nothing (the engine thread must never block on
        // a pause nobody owns).
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        subscribe_network(&state, &mut session).await;
        let (tx, rx) = std::sync::mpsc::channel::<InterceptDecision>();
        let paused =
            target_event_to_bidi_events(&state, &session, &auth_paused_event("req-1", tx, ctx1.parse().unwrap()));
        assert!(paused.is_empty(), "no blocked event without a match");
        assert!(
            matches!(
                rx.try_recv(),
                Ok(InterceptDecision::Continue {
                    url: None,
                    method: None,
                    headers: None,
                    post_data: None,
                })
            ),
            "pause auto-continued"
        );
    }

    #[tokio::test]
    async fn continue_with_auth_validation() {
        let state = test_state();
        let mut session = new_session(&state).await;
        subscribe_network(&state, &mut session).await;
        // Param validation beats the unknown id (same order as
        // the other decision commands): missing action, unknown
        // action, provideCredentials without credentials, a
        // non-password credential type, missing username /
        // password, and credentials with default / cancel.
        for (i, params) in [
            (1, json!({"request": "req-nope"})),
            (
                2,
                json!({"request": "req-nope", "action": "provideCredentials"}),
            ),
            (
                3,
                json!({"request": "req-nope", "action": "provideCredentials", "credentials": {"type": "basic", "username": "u", "password": "p"}}),
            ),
            (
                4,
                json!({"request": "req-nope", "action": "provideCredentials", "credentials": {"type": "password", "password": "p"}}),
            ),
            (
                5,
                json!({"request": "req-nope", "action": "provideCredentials", "credentials": {"type": "password", "username": "u"}}),
            ),
            (
                6,
                json!({"request": "req-nope", "action": "default", "credentials": {"type": "password", "username": "u", "password": "p"}}),
            ),
            (
                7,
                json!({"request": "req-nope", "action": "cancel", "credentials": {"type": "password", "username": "u", "password": "p"}}),
            ),
            (8, json!({"request": "req-nope", "action": "retry"})),
        ] {
            let (resp, _) = dispatch(
                &state,
                &mut session,
                json!(i),
                "network.continueWithAuth",
                &params,
            )
            .await;
            assert_eq!(resp["type"], "error", "continueWithAuth {params}: {resp}");
            assert_eq!(resp["error"], "invalid argument");
        }
        // Valid params, unknown request: `no such request`,
        // message verbatim.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(9),
            "network.continueWithAuth",
            &json!({"request": "req-nope", "action": "default"}),
        )
        .await;
        assert_eq!(resp["type"], "error");
        assert_eq!(resp["error"], "no such request");
        assert_eq!(
            resp["message"],
            "No resource with given identifier found",
            "unknown-id message verbatim: {resp}"
        );
    }

    #[tokio::test]
    async fn auth_phase_validation() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        subscribe_network(&state, &mut session).await;
        // A request-phase pause (req-1) and an auth-phase pause
        // (req-2) on the same session.
        let _req_icpt = add_intercept_for_blank(&state, &mut session).await;
        let _auth_icpt = add_auth_intercept_for_blank(&state, &mut session).await;
        let (tx1, rx1) = std::sync::mpsc::channel::<InterceptDecision>();
        let held = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                events: synthetic_rws("req-1"),
            },
        );
        assert!(held.is_empty(), "RWS held while armed");
        let paused = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::FetchPaused {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                interception_id: "intercept-1".to_string(),
                url: "http://127.0.0.1:9/doc".to_string(),
                method: "GET".to_string(),
                headers: vec![],
                resource_type: "Document".to_string(),
                network_request_id: "req-1".to_string(),
                decision_tx: PauseDecision::new(tx1),
            },
        );
        assert_eq!(paused.len(), 1, "request pause converts");
        let (tx2, rx2) = std::sync::mpsc::channel::<InterceptDecision>();
        let paused =
            target_event_to_bidi_events(&state, &session, &auth_paused_event("req-2", tx2, ctx1.parse().unwrap()));
        assert_eq!(paused.len(), 1, "auth pause converts: {paused:?}");
        // Every other decision command on the AUTH pause:
        // invalid argument — and the pause stays open.
        for (i, method, params) in [
            (
                2,
                "network.continueRequest",
                json!({"request": "req-2"}),
            ),
            (
                3,
                "network.continueResponse",
                json!({"request": "req-2"}),
            ),
            (
                4,
                "network.provideResponse",
                json!({"request": "req-2", "statusCode": 200}),
            ),
            (5, "network.failRequest", json!({"request": "req-2"})),
        ] {
            let (resp, _) = dispatch(&state, &mut session, json!(i), method, &params).await;
            assert_eq!(resp["type"], "error", "{method} at auth phase: {resp}");
            assert_eq!(resp["error"], "invalid argument");
        }
        // `continueWithAuth` on the REQUEST pause: invalid
        // argument — and that pause stays open too.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(6),
            "network.continueWithAuth",
            &json!({"request": "req-1", "action": "default"}),
        )
        .await;
        assert_eq!(resp["type"], "error", "continueWithAuth at request phase: {resp}");
        assert_eq!(resp["error"], "invalid argument");
        // The correct commands now succeed, carrying the
        // decisions to the hook.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(7),
            "network.continueWithAuth",
            &json!({"request": "req-2", "action": "provideCredentials", "credentials": {"type": "password", "username": "u", "password": "p"}}),
        )
        .await;
        assert_eq!(resp["type"], "success", "continueWithAuth reply: {resp}");
        assert!(
            matches!(
                rx2.try_recv(),
                Ok(InterceptDecision::ContinueWithAuth {
                    credentials: Some((u, p))
                }) if u == "u" && p == "p"
            ),
            "auth decision reached the hook"
        );
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(8),
            "network.continueRequest",
            &json!({"request": "req-1"}),
        )
        .await;
        assert_eq!(resp["type"], "success", "continueRequest reply: {resp}");
        assert!(
            matches!(
                rx1.try_recv(),
                Ok(InterceptDecision::Continue {
                    url: None,
                    method: None,
                    headers: None,
                    post_data: None,
                })
            ),
            "request decision reached the hook"
        );
    }

    fn synthetic_loading_finished(request_id: &str) -> Vec<NetworkEvent> {
        vec![NetworkEvent::LoadingFinished {
            request_id: request_id.to_string(),
            encoded_data_length: 11,
            response: json!({
                "url": "http://127.0.0.1:9/doc",
                "status": 200,
                "statusText": "OK",
                "headers": {"content-type": "text/html"},
                "mimeType": "text/html",
                "fromDiskCache": false,
                "encodedDataLength": 11,
            }),
            redirect_count: 0,
            protocol: "http/1.1".to_string(),
            from_cache: false,
            kind: NetworkKind::Document,
            timestamp: 1794300000.7,
        }]
    }

    fn synthetic_loading_failed(request_id: &str) -> Vec<NetworkEvent> {
        vec![NetworkEvent::LoadingFailed {
            request_id: request_id.to_string(),
            kind: NetworkKind::Document,
            error_text: "net::ERR_ABORTED".to_string(),
            url: "http://127.0.0.1:9/doc".to_string(),
            redirect_count: 0,
            timestamp: 1794300000.7,
        }]
    }

    #[tokio::test]
    async fn response_started_intercept_arms_target_and_holds_rws() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let _intercept = add_response_intercept_for_blank(&state, &mut session).await;
        // A response-only intercept arms the hook — the
        // rearm unions ALL of a session's intercepts' targets
        // regardless of phase, so the engine consults the hook
        // for this target.
        let armed = state
            .sessions
            .with_session(session.as_ref().unwrap(), |s| s.armed_targets.contains(&ctx1.parse().unwrap()))
            .unwrap_or(false);
        assert!(armed, "target 1 armed by a response-only intercept");
        // And it HOLDS the RWS (M61 fix): the pump defers
        // unblocked events until the command completes while a
        // blocked event goes live immediately, so an
        // immediately-emitted RWS would still be sitting in the
        // deferred queue when the blocked `responseStarted`
        // arrives — and the driver cannot route a
        // `responseStarted` for a request it has never seen.
        subscribe_network(&state, &mut session).await;
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                events: synthetic_rws("req-1"),
            },
        );
        assert!(events.is_empty(), "RWS held while armed: {events:?}");
        let held = state
            .sessions
            .with_session(session.as_ref().unwrap(), |s| {
                s.held.contains_key("req-1")
            })
            .unwrap_or(false);
        assert!(held, "RWS sits in the held map");
        // The response pause flushes it FIRST, then the blocked
        // event — in order, in one batch.
        let (tx, _rx) = std::sync::mpsc::channel::<InterceptDecision>();
        let paused =
            target_event_to_bidi_events(&state, &session, &response_paused_event("req-1", tx, ctx1.parse().unwrap()));
        assert_eq!(paused.len(), 2, "held RWS + blocked responseStarted");
        assert_eq!(paused[0].method, "network.beforeRequestSent");
        assert_eq!(paused[0].params["isBlocked"], json!(false));
        assert_eq!(paused[1].method, "network.responseStarted");
        assert_eq!(paused[1].params["isBlocked"], json!(true));
    }

    #[tokio::test]
    async fn response_pause_converts_to_blocked_response_started() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        subscribe_network(&state, &mut session).await;
        let intercept = add_response_intercept_for_blank(&state, &mut session).await;
        let (tx, _rx) = std::sync::mpsc::channel::<InterceptDecision>();
        let paused =
            target_event_to_bidi_events(&state, &session, &response_paused_event("req-1", tx, ctx1.parse().unwrap()));
        assert_eq!(paused.len(), 1, "exactly one blocked event");
        let ev = &paused[0];
        assert_eq!(ev.method, "network.responseStarted");
        assert_eq!(ev.params["isBlocked"], json!(true));
        assert_eq!(ev.params["intercepts"], json!([intercept]));
        assert_eq!(ev.params["context"], json!(ctx1));
        assert_eq!(
            ev.params["navigation"],
            json!("req-1"),
            "a document request is its own navigation"
        );
        assert_eq!(ev.params["redirectCount"], json!(0));
        assert_eq!(ev.params["request"]["request"], json!("req-1"));
        assert_eq!(
            ev.params["request"]["url"],
            json!("http://127.0.0.1:9/doc")
        );
        assert_eq!(ev.params["response"]["status"], json!(200));
        assert_eq!(ev.params["response"]["statusText"], json!("OK"));
        assert_eq!(ev.params["response"]["protocol"], json!("http/1.1"));
        assert_eq!(ev.params["response"]["fromCache"], json!(false));
        assert_eq!(ev.params["response"]["mimeType"], json!("text/html"));
        assert_eq!(ev.params["response"]["bytesReceived"], json!(11));
        assert_eq!(
            ev.params["response"]["headers"],
            json!([{"name": "content-type", "value": "text/html"}])
        );
        // The pause is recorded pending at the response phase.
        let phase = state
            .sessions
            .with_session(session.as_ref().unwrap(), |s| {
                s.pending.get("req-1").map(|(_, phase, _)| *phase)
            })
            .flatten();
        assert_eq!(phase, Some(InterceptPhase::Response));
    }

    #[tokio::test]
    async fn response_pause_no_match_auto_continues() {
        // No intercept at all: the pause auto-continues and
        // emits nothing (the engine thread must never block on
        // a pause nobody owns).
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        subscribe_network(&state, &mut session).await;
        let (tx, rx) = std::sync::mpsc::channel::<InterceptDecision>();
        let paused =
            target_event_to_bidi_events(&state, &session, &response_paused_event("req-1", tx, ctx1.parse().unwrap()));
        assert!(paused.is_empty(), "no blocked event without a match");
        assert!(
            matches!(
                rx.try_recv(),
                Ok(InterceptDecision::Continue {
                    url: None,
                    method: None,
                    headers: None,
                    post_data: None,
                })
            ),
            "pause auto-continued"
        );
    }

    #[tokio::test]
    async fn decision_phase_validation() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        subscribe_network(&state, &mut session).await;
        // A request-phase pause (req-1) and a response-phase
        // pause (req-2) on the same session.
        let _req_icpt = add_intercept_for_blank(&state, &mut session).await;
        let _resp_icpt = add_response_intercept_for_blank(&state, &mut session).await;
        let (tx1, rx1) = std::sync::mpsc::channel::<InterceptDecision>();
        let held = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                events: synthetic_rws("req-1"),
            },
        );
        assert!(held.is_empty(), "RWS held while armed");
        let paused = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::FetchPaused {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                interception_id: "intercept-1".to_string(),
                url: "http://127.0.0.1:9/doc".to_string(),
                method: "GET".to_string(),
                headers: vec![],
                resource_type: "Document".to_string(),
                network_request_id: "req-1".to_string(),
                decision_tx: PauseDecision::new(tx1),
            },
        );
        assert_eq!(paused.len(), 1, "request pause converts");
        let (tx2, rx2) = std::sync::mpsc::channel::<InterceptDecision>();
        let paused =
            target_event_to_bidi_events(&state, &session, &response_paused_event("req-2", tx2, ctx1.parse().unwrap()));
        assert_eq!(paused.len(), 1, "response pause converts: {paused:?}");
        // `continueRequest` on the RESPONSE pause: invalid
        // argument — and the pause stays open.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "network.continueRequest",
            &json!({"request": "req-2"}),
        )
        .await;
        assert_eq!(resp["type"], "error", "continueRequest at response phase: {resp}");
        assert_eq!(resp["error"], "invalid argument");
        // `continueResponse` on the REQUEST pause: invalid
        // argument — and that pause stays open too.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "network.continueResponse",
            &json!({"request": "req-1"}),
        )
        .await;
        assert_eq!(resp["type"], "error", "continueResponse at request phase: {resp}");
        assert_eq!(resp["error"], "invalid argument");
        // The correct commands now succeed, carrying the
        // decisions to the hook.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(4),
            "network.continueResponse",
            &json!({"request": "req-2", "statusCode": 418, "headers": [{"name": "x-override", "value": {"type": "string", "value": "yes"}}]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "continueResponse reply: {resp}");
        assert!(
            matches!(
                rx2.try_recv(),
                Ok(InterceptDecision::ContinueResponse {
                    status: Some(418),
                    headers: Some(_)
                })
            ),
            "decision reached the hook"
        );
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(5),
            "network.continueRequest",
            &json!({"request": "req-1"}),
        )
        .await;
        assert_eq!(resp["type"], "success", "continueRequest reply: {resp}");
        assert!(
            matches!(
                rx1.try_recv(),
                Ok(InterceptDecision::Continue {
                    url: None,
                    method: None,
                    headers: None,
                    post_data: None,
                })
            ),
            "request decision reached the hook"
        );
        // `provideResponse` and `failRequest` are valid at
        // EITHER phase: two fresh response pauses, one of each.
        for (i, method, req) in [
            (6, "network.provideResponse", "req-3"),
            (7, "network.failRequest", "req-4"),
        ] {
            let (tx, rx) = std::sync::mpsc::channel::<InterceptDecision>();
            let paused =
                target_event_to_bidi_events(&state, &session, &response_paused_event(req, tx, ctx1.parse().unwrap()));
            assert_eq!(paused.len(), 1, "{method}: pause converts");
            let mut params = json!({"request": req});
            if method == "network.provideResponse" {
                params["statusCode"] = json!(200);
                params["body"] = json!({"type": "string", "value": "alt"});
            }
            let (resp, _) = dispatch(&state, &mut session, json!(i), method, &params).await;
            assert_eq!(resp["type"], "success", "{method} at response phase: {resp}");
            assert!(rx.try_recv().is_ok(), "{method} decision reached the hook");
        }
    }

    #[tokio::test]
    async fn blocked_response_started_suppresses_later_response_received() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        subscribe_network(&state, &mut session).await;
        let _intercept = add_response_intercept_for_blank(&state, &mut session).await;
        let (tx, _rx) = std::sync::mpsc::channel::<InterceptDecision>();
        let paused =
            target_event_to_bidi_events(&state, &session, &response_paused_event("req-1", tx, ctx1.parse().unwrap()));
        assert_eq!(paused.len(), 1);
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "network.continueResponse",
            &json!({"request": "req-1"}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        // The engine's `ResponseReceived` for the same id is the
        // SAME response — suppressed, not a second event.
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                events: synthetic_response_started("req-1"),
            },
        );
        assert!(
            events.is_empty(),
            "RR suppressed after blocked responseStarted: {events:?}"
        );
        // `LoadingFinished` still produces `responseCompleted`.
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                events: synthetic_loading_finished("req-1"),
            },
        );
        assert_eq!(events.len(), 1, "responseCompleted still fires");
        assert_eq!(events[0].method, "network.responseCompleted");
        assert_eq!(events[0].params["response"]["status"], json!(200));
        // The fail path: a response pause answered with
        // `failRequest` produces `LoadingFailed`, and its
        // `fetchError` MUST still be emitted (the marker is
        // consumed, not the error).
        let (tx2, _rx2) = std::sync::mpsc::channel::<InterceptDecision>();
        let paused =
            target_event_to_bidi_events(&state, &session, &response_paused_event("req-2", tx2, ctx1.parse().unwrap()));
        assert_eq!(paused.len(), 1);
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "network.failRequest",
            &json!({"request": "req-2"}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        let events = target_event_to_bidi_events(
            &state,
            &session,
            &TargetEvent::NetworkEvents {
                target_id: ctx1.parse().unwrap(),
                browser_context_id: "default".to_string(),
                events: synthetic_loading_failed("req-2"),
            },
        );
        assert_eq!(events.len(), 1, "fetchError still fires after failRequest");
        assert_eq!(events[0].method, "network.fetchError");
        assert_eq!(events[0].params["errorText"], json!("net::ERR_ABORTED"));
    }

    #[tokio::test]
    async fn dispatch_network_decision_answers_continue_response_inline() {
        // The pump's inline path (`server.rs`) answers decisions
        // through `dispatch_network_decision` — prove a
        // `continueResponse` goes through it (the pump's
        // `is_network_decision` gate is exercised end-to-end by
        // Gate 1, where a decision arrives mid-navigate).
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let _intercept = add_response_intercept_for_blank(&state, &mut session).await;
        let (tx, rx) = std::sync::mpsc::channel::<InterceptDecision>();
        let paused =
            target_event_to_bidi_events(&state, &session, &response_paused_event("req-1", tx, ctx1.parse().unwrap()));
        assert_eq!(paused.len(), 1);
        let resp = dispatch_network_decision(
            &state,
            &session,
            &json!(9),
            "network.continueResponse",
            &json!({"request": "req-1", "statusCode": 200}),
        );
        assert_eq!(resp["type"], "success", "inline reply: {resp}");
        assert!(
            matches!(
                rx.try_recv(),
                Ok(InterceptDecision::ContinueResponse {
                    status: Some(200),
                    headers: None
                })
            ),
            "decision reached the hook via the inline path"
        );
    }

    // --- M63: interception follows new tabs (auto-arm) ----------

    async fn add_global_intercept(
        state: &Arc<ServerState>,
        session: &mut Option<String>,
    ) -> String {
        // NO `contexts`: the intercept covers every live target
        // (the blank tab 1) and — M63 — every tab created later.
        let (resp, _) = dispatch(
            state,
            session,
            json!(1),
            "network.addIntercept",
            &json!({"phases": ["beforeRequestSent"]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "addIntercept reply: {resp}");
        resp["result"]["intercept"]
            .as_str()
            .expect("intercept id")
            .to_string()
    }

    fn created_event(tab_id: u64) -> TargetEvent {
        TargetEvent::Created {
            target: TargetInfo::page(tab_id, String::new(), "about:blank".to_string(), true),
        }
    }

    fn intercept_targets(state: &Arc<ServerState>, session: &Option<String>, id: &str) -> Vec<u64> {
        state
            .sessions
            .with_session(session.as_ref().unwrap(), |s| {
                s.intercepts.get(id).map(|i| i.targets.clone())
            })
            .flatten()
            .unwrap_or_default()
    }

    fn is_armed(state: &Arc<ServerState>, session: &Option<String>, target_id: u64) -> bool {
        state
            .sessions
            .with_session(session.as_ref().unwrap(), |s| {
                s.armed_targets.contains(&target_id)
            })
            .unwrap_or(false)
    }

    #[tokio::test]
    async fn created_auto_arms_global_intercept() {
        // A global intercept (no `contexts`) gains a tab
        // created AFTER the add: the tab lands in the
        // intercept's `targets` AND in `armed_targets`, and
        // the actor refcount moves (the hook is armed for it).
        let state = test_state();
        let ctx1: u64 = blank_ctx(&state).await.parse().unwrap();
        let mut session = new_session(&state).await;
        let id = add_global_intercept(&state, &mut session).await;
        assert_eq!(intercept_targets(&state, &session, &id), vec![ctx1]);
        assert!(!state.actor.is_interception_enabled(2));
        let _events = target_event_to_bidi_events(&state, &session, &created_event(2));
        assert_eq!(intercept_targets(&state, &session, &id), vec![ctx1, 2]);
        assert!(is_armed(&state, &session, 2));
        assert!(
            state.actor.is_interception_enabled(2),
            "actor refcount moved for the auto-armed tab"
        );
        // A second Created for the same tab is a no-op (no
        // duplicate target, no double refcount unit).
        let _events = target_event_to_bidi_events(&state, &session, &created_event(2));
        assert_eq!(intercept_targets(&state, &session, &id), vec![ctx1, 2]);
    }

    #[tokio::test]
    async fn created_does_not_arm_explicit_contexts_intercept() {
        // Spec-faithful: an intercept with explicit `contexts`
        // never gains a tab created later — the new tab is not
        // in the list, so it is never armed.
        let state = test_state();
        let ctx1: u64 = blank_ctx(&state).await.parse().unwrap();
        let mut session = new_session(&state).await;
        let id = add_intercept_for_blank(&state, &mut session).await;
        assert_eq!(intercept_targets(&state, &session, &id), vec![ctx1]);
        let _events = target_event_to_bidi_events(&state, &session, &created_event(2));
        assert_eq!(intercept_targets(&state, &session, &id), vec![ctx1]);
        assert!(!is_armed(&state, &session, 2));
        assert!(!state.actor.is_interception_enabled(2));
    }

    #[tokio::test]
    async fn remove_intercept_disarms_auto_armed_tab() {
        // Removing the global intercept disarms its auto-armed
        // targets: the union recomputes, the refcount drops.
        let state = test_state();
        let mut session = new_session(&state).await;
        let id = add_global_intercept(&state, &mut session).await;
        let _events = target_event_to_bidi_events(&state, &session, &created_event(2));
        assert!(state.actor.is_interception_enabled(2));
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "network.removeIntercept",
            &json!({"intercept": id}),
        )
        .await;
        assert_eq!(resp["type"], "success", "removeIntercept reply: {resp}");
        assert!(!is_armed(&state, &session, 2));
        assert!(!state.actor.is_interception_enabled(2));
        assert!(!state.actor.is_interception_enabled(1));
    }

    #[tokio::test]
    async fn created_with_no_intercepts_is_noop() {
        // No intercepts → the Created arm does nothing (and no
        // session at all → nothing to arm for, no panic).
        let state = test_state();
        let mut session = new_session(&state).await;
        let _events = target_event_to_bidi_events(&state, &session, &created_event(2));
        assert!(!is_armed(&state, &session, 2));
        assert!(!state.actor.is_interception_enabled(2));
        let no_session: Option<String> = None;
        let _events = target_event_to_bidi_events(&state, &no_session, &created_event(3));
        assert!(!state.actor.is_interception_enabled(3));
    }

    // --- M204 ANTRE-2 batch B (A200-M15..M18) ---

    #[tokio::test]
    async fn m204_session_new_capabilities_are_negotiated_not_echoed() {
        let state = test_state();
        let mut session = None;
        // Puppeteer's shape: vendor extensions must not come
        // back as if honored; the returned set is Veyra's own.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(1),
            "session.new",
            &json!({"capabilities": {"alwaysMatch": {
                "acceptInsecureCerts": false,
                "unhandledPromptBehavior": {"default": "ignore"},
                "webSocketUrl": true,
                "goog:prerenderingDisabled": true,
            }}}),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp}");
        let caps = &resp["result"]["capabilities"];
        assert_eq!(caps["browserName"], "veyra");
        assert_eq!(caps["acceptInsecureCerts"], false);
        assert!(caps.get("goog:prerenderingDisabled").is_none(), "caps: {caps}");
        assert!(caps.get("alwaysMatch").is_none(), "caps: {caps}");
        assert!(
            caps["webSocketUrl"].as_str().unwrap().starts_with("ws://127.0.0.1:"),
            "caps: {caps}"
        );
        // Double-new on the same connection: rejected, and the
        // first session is neither replaced nor leaked.
        let first_id = session.clone().unwrap();
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "session.new",
            &json!({"capabilities": {}}),
        )
        .await;
        assert_eq!(resp["type"], "error", "resp: {resp}");
        assert_eq!(resp["error"], "session not created");
        assert_eq!(session.as_deref(), Some(first_id.as_str()));
        assert_eq!(state.sessions.len(), 1);
        // After session.end a fresh session.new works.
        let (resp, _) = dispatch(&state, &mut session, json!(3), "session.end", &json!({})).await;
        assert_eq!(resp["type"], "success");
        assert_eq!(state.sessions.len(), 0);
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(4),
            "session.new",
            &json!({"capabilities": {}}),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp}");
        assert_eq!(state.sessions.len(), 1);
    }

    #[tokio::test]
    async fn m204_session_new_unsatisfiable_capabilities_create_nothing() {
        let state = test_state();
        let mut session = None;
        for caps in [
            json!({"alwaysMatch": {"acceptInsecureCerts": true}}),
            json!({"alwaysMatch": {"browserName": "chrome"}}),
            json!({"alwaysMatch": {"proxy": {"proxyType": "manual"}}}),
        ] {
            let (resp, _) = dispatch(
                &state,
                &mut session,
                json!(1),
                "session.new",
                &json!({"capabilities": caps}),
            )
            .await;
            assert_eq!(resp["error"], "session not created", "resp: {resp}");
            assert!(session.is_none());
            assert_eq!(state.sessions.len(), 0, "failed new leaked a session");
        }
        // Unrecognized capability name: invalid argument.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "session.new",
            &json!({"capabilities": {"alwaysMatch": {"frobnicate": true}}}),
        )
        .await;
        assert_eq!(resp["error"], "invalid argument", "resp: {resp}");
        assert_eq!(state.sessions.len(), 0);
        // firstMatch fallback: chrome first, then anything.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "session.new",
            &json!({"capabilities": {"firstMatch": [{"browserName": "chrome"}, {}]}}),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp}");
        assert_eq!(resp["result"]["capabilities"]["browserName"], "veyra");
    }

    #[tokio::test]
    async fn m204_subscription_context_filter_is_enforced() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        // Second tab (the one outside the scope).
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "browsingContext.create",
            &json!({"type": "tab"}),
        )
        .await;
        let ctx2 = resp["result"]["context"].as_str().unwrap().to_string();
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "session.subscribe",
            &json!({"events": ["browsingContext", "script"], "contexts": [ctx1.clone()]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp}");
        let load = |ctx: &str| TargetEvent::LoadFired {
            target_id: ctx.parse().unwrap(),
            url: "about:blank".to_string(),
            loader_id: "loader-x".to_string(),
            browser_context_id: "default".to_string(),
        };
        let events = target_event_to_bidi_events(&state, &session, &load(&ctx1));
        assert_eq!(events.len(), 1, "in-scope load dropped: {events:?}");
        assert_eq!(events[0].method, "browsingContext.load");
        let events = target_event_to_bidi_events(&state, &session, &load(&ctx2));
        assert!(events.is_empty(), "out-of-scope load delivered: {events:?}");
        // Unknown context in a scoped subscribe: honest error.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(4),
            "session.subscribe",
            &json!({"events": ["browsingContext"], "contexts": ["424242"]}),
        )
        .await;
        assert_eq!(resp["error"], "no such browsing context", "resp: {resp}");
        // Global subscribe unions over the scoped one.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(5),
            "session.subscribe",
            &json!({"events": ["browsingContext"]}),
        )
        .await;
        assert_eq!(resp["type"], "success");
        let events = target_event_to_bidi_events(&state, &session, &load(&ctx2));
        assert_eq!(events.len(), 1, "global union lost: {events:?}");
    }

    #[tokio::test]
    async fn m204_subscription_user_context_filter_is_enforced() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "browser.createUserContext",
            &json!({}),
        )
        .await;
        let uc = resp["result"]["userContext"].as_str().unwrap().to_string();
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "browsingContext.create",
            &json!({"type": "tab", "userContext": uc.clone()}),
        )
        .await;
        let ctx_uc = resp["result"]["context"].as_str().unwrap().to_string();
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(4),
            "session.subscribe",
            &json!({"events": ["browsingContext"], "userContexts": [uc.clone()]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp}");
        let load = |ctx: &str, uc: &str| TargetEvent::LoadFired {
            target_id: ctx.parse().unwrap(),
            url: "about:blank".to_string(),
            loader_id: "loader-y".to_string(),
            browser_context_id: uc.to_string(),
        };
        let events = target_event_to_bidi_events(&state, &session, &load(&ctx_uc, &uc));
        assert_eq!(events.len(), 1, "in-scope load dropped: {events:?}");
        let events = target_event_to_bidi_events(&state, &session, &load(&ctx1, "default"));
        assert!(events.is_empty(), "default-context load delivered: {events:?}");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(5),
            "session.subscribe",
            &json!({"events": ["browsingContext"], "userContexts": ["ctx-nope"]}),
        )
        .await;
        assert_eq!(resp["error"], "no such user context", "resp: {resp}");
    }

    #[tokio::test]
    async fn m204_preload_user_context_scope_is_real() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = new_session(&state).await;
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(2),
            "browser.createUserContext",
            &json!({}),
        )
        .await;
        let uc = resp["result"]["userContext"].as_str().unwrap().to_string();
        // Register BEFORE any tab exists in the user context:
        // a tab created later in it must still get the script,
        // and the default context's tab must not.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "script.addPreloadScript",
            &json!({"functionDeclaration": "globalThis.__uc = 9;", "userContexts": [uc.clone()]}),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp}");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(4),
            "browsingContext.create",
            &json!({"type": "tab", "userContext": uc.clone()}),
        )
        .await;
        let ctx_uc = resp["result"]["context"].as_str().unwrap().to_string();
        for (id, ctx) in [(5, ctx_uc.as_str()), (6, ctx1.as_str())] {
            let (resp, _) = dispatch(
                &state,
                &mut session,
                json!(id),
                "browsingContext.navigate",
                &json!({"context": ctx, "url": "about:blank"}),
            )
            .await;
            assert_eq!(resp["type"], "success", "navigate {ctx}: {resp}");
        }
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(7),
            "script.evaluate",
            &json!({"expression": "globalThis.__uc", "target": {"context": ctx_uc}}),
        )
        .await;
        assert_eq!(resp["result"]["result"], json!({"type": "number", "value": 9}));
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(8),
            "script.evaluate",
            &json!({"expression": "globalThis.__uc", "target": {"context": ctx1}}),
        )
        .await;
        assert_eq!(resp["result"]["result"], json!({"type": "undefined"}));
        // Unknown user context is still the spec error.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(9),
            "script.addPreloadScript",
            &json!({"functionDeclaration": "1;", "userContexts": ["ctx-nope"]}),
        )
        .await;
        assert_eq!(resp["error"], "no such user context", "resp: {resp}");
    }

    #[tokio::test]
    async fn m204_realm_id_rotates_on_navigation_and_stale_id_is_rejected() {
        let state = test_state();
        let ctx1 = blank_ctx(&state).await;
        let mut session = script_subscribed_session(&state).await;
        let recreated = |loader: &str| TargetEvent::ContextsRecreated {
            target_id: ctx1.parse().unwrap(),
            url: "about:blank".to_string(),
            browser_context_id: "default".to_string(),
            loader_id: loader.to_string(),
        };
        let events = target_event_to_bidi_events(&state, &session, &recreated("loader-a"));
        assert_eq!(events.len(), 2, "events: {events:?}");
        assert_eq!(events[0].params["realm"], format!("realm-{ctx1}"));
        assert_eq!(events[1].params["realm"], format!("realm-{ctx1}g1"));
        // Same broadcast forwarded by another connection: same
        // pair, no second rotation.
        let events = target_event_to_bidi_events(&state, &session, &recreated("loader-a"));
        assert_eq!(events[0].params["realm"], format!("realm-{ctx1}"));
        assert_eq!(events[1].params["realm"], format!("realm-{ctx1}g1"));
        // getRealms names the new realm.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(3),
            "script.getRealms",
            &json!({"context": ctx1.clone()}),
        )
        .await;
        assert_eq!(resp["result"]["realms"][0]["realm"], format!("realm-{ctx1}g1"));
        // The stale id is rejected; the current one evaluates.
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(4),
            "script.evaluate",
            &json!({"expression": "1", "target": {"realm": format!("realm-{ctx1}")}}),
        )
        .await;
        assert_eq!(resp["type"], "error", "resp: {resp}");
        assert_eq!(resp["error"], "invalid argument");
        let (resp, _) = dispatch(
            &state,
            &mut session,
            json!(5),
            "script.evaluate",
            &json!({"expression": "1", "target": {"realm": format!("realm-{ctx1}g1")}}),
        )
        .await;
        assert_eq!(resp["type"], "success", "resp: {resp}");
        // Next navigation rotates again.
        let events = target_event_to_bidi_events(&state, &session, &recreated("loader-b"));
        assert_eq!(events[0].params["realm"], format!("realm-{ctx1}g1"));
        assert_eq!(events[1].params["realm"], format!("realm-{ctx1}g2"));
    }
}
