//! M270 service worker tier 1: register/lifecycle/fetch/
//! message/waitUntil/skipWaiting/claim/matchAll, realm per
//! registration (same-thread, the M120 worker shape — Boa
//! `Context` is `!Send`), caches + registrations persisted
//! to disk per origin when a profile dir is set.
//!
//! Honest absent: push, sync, periodicSync, navigation
//! preload, module workers (`type:"module"` rejects),
//! router. Fetch interception covers page `fetch()`,
//! document navigation, and subresource loads (M271:
//! img/script/link/css via the engine resource loader).
//!
//! Freshness (El 2026-12-30, every website always fresh):
//! the SW script update check always revalidates
//! (`Cache-Control: no-cache` on the script fetch), and the
//! engine revalidates document navigations the same way;
//! hashed assets may serve from cache; offline is fallback.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use boa_engine::object::builtins::{JsArray, JsFunction, JsPromise};
use boa_engine::object::ObjectInitializer;
use boa_engine::{
    js_string, Context, JsData, JsError as BoaError, JsObject, JsValue as BoaValue,
};
use boa_gc::{custom_trace, Finalize, Trace};

use crate::bindings::{
    arg_string, call_listener_callback, define_accessor, define_data, get_from_refs, js_bool,
    js_str, native_fn, promise_resolve, reject_dom_exception, reject_type_error,
    resolve_url_input, set_method, set_to_string_tag, store_in_refs, type_error, EventState,
    ResponseData,
};
use crate::indexed_db::IdbValue;
use crate::request_bindings::{build_request_object, RequestData};
use crate::runtime::{BoaRuntime, FetchResult, HostState, JsError, ListenerEntry};
use crate::storage::origin_of;
use crate::sw_store::{SwRegistration, SwState, SwStore};

pub type SwStoreRc = Rc<RefCell<SwStore>>;

thread_local! {
    /// Live SW realms: (store ptr, context, scope) -> runtime.
    static REALMS: RefCell<HashMap<(usize, String, String), Rc<RefCell<BoaRuntime>>>> =
        RefCell::new(HashMap::new());
}

fn realm_key(store: &SwStoreRc, context: &str, scope: &str) -> (usize, String, String) {
    (Rc::as_ptr(store) as usize, context.to_string(), scope.to_string())
}

pub(crate) fn drop_realm(store: &SwStoreRc, context: &str, scope: &str) {
    REALMS.with(|r| {
        r.borrow_mut().remove(&realm_key(store, context, scope));
    });
}

/// Get-or-create the realm for a registration, evaluating
/// the current script source on first creation.
pub(crate) fn ensure_realm(
    store: &SwStoreRc,
    context: &str,
    scope: &str,
) -> Result<Rc<RefCell<BoaRuntime>>, String> {
    let key = realm_key(store, context, scope);
    if let Some(rt) = REALMS.with(|r| r.borrow().get(&key).cloned()) {
        return Ok(rt);
    }
    let reg = store
        .borrow()
        .registration(context, scope)
        .cloned()
        .ok_or_else(|| "no such registration".to_string())?;
    let mut runtime = BoaRuntime::new_service_worker(store, context, &reg)
        .map_err(|e| e.message)?;
    let _ = runtime.eval(&reg.script_source, &reg.script_url);
    let rc = Rc::new(RefCell::new(runtime));
    REALMS.with(|r| {
        r.borrow_mut().insert(key, rc.clone());
    });
    Ok(rc)
}

// ---------- event dispatch inside the SW realm ----------

#[derive(Default)]
pub(crate) struct SwEventInner {
    wait_until: Vec<JsObject>,
    respond: Option<JsObject>,
    responded: bool,
}

fn make_sw_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    kind: &str,
    inner: &Rc<RefCell<SwEventInner>>,
    extra: Vec<(&str, BoaValue)>,
) -> JsObject {
    let obj = ObjectInitializer::new(ctx).build();
    let _ = define_data(&obj, "type", js_str(kind), false, true, false, ctx);
    let _ = define_data(&obj, "isTrusted", js_bool(true), false, true, false, ctx);
    for (k, v) in extra {
        let _ = define_data(&obj, k, v, false, true, false, ctx);
    }
    let inner_w = inner.clone();
    set_method(&obj, ctx, state, "waitUntil", 1, move |_t, args, _s, _c| {
        if let Some(p) = args.first().and_then(|v| v.as_object()) {
            inner_w.borrow_mut().wait_until.push(p.clone());
        }
        Ok(BoaValue::undefined())
    });
    let inner_r = inner.clone();
    set_method(&obj, ctx, state, "respondWith", 1, move |_t, args, _s, _c| {
        let mut i = inner_r.borrow_mut();
        i.responded = true;
        i.respond = args.first().and_then(|v| v.as_object());
        Ok(BoaValue::undefined())
    });
    set_method(&obj, ctx, state, "preventDefault", 0, |_t, _a, _s, _c| {
        Ok(BoaValue::undefined())
    });
    set_method(&obj, ctx, state, "stopPropagation", 0, |_t, _a, _s, _c| {
        Ok(BoaValue::undefined())
    });
    obj
}

/// Tick the realm until every waitUntil/respond promise
/// settles (bounded; same-thread honest timeout).
fn settle_realm(runtime: &Rc<RefCell<BoaRuntime>>, inner: &Rc<RefCell<SwEventInner>>) {
    // Always tick a few rounds: async handlers without
    // waitUntil (message) still need microtasks to run.
    for round in 0..500 {
        let pending = {
            let i = inner.borrow();
            let mut objs: Vec<JsObject> = i.wait_until.clone();
            if let Some(r) = &i.respond {
                objs.push(r.clone());
            }
            objs.iter().any(|o| {
                JsPromise::from_object(o.clone())
                    .map(|p| {
                        matches!(
                            p.state(),
                            boa_engine::builtins::promise::PromiseState::Pending
                        )
                    })
                    .unwrap_or(false)
            })
        };
        if !pending && round >= 10 {
            return;
        }
        runtime.borrow_mut().tick(std::time::Instant::now());
    }
}

pub(crate) fn dispatch_sw_event(
    store: &SwStoreRc,
    context: &str,
    scope: &str,
    kind: &str,
    extra: Vec<(&str, BoaValue)>,
    build_extra: Option<&dyn Fn(&mut Context, &Rc<RefCell<HostState>>) -> Vec<(&'static str, BoaValue)>>,
) -> Result<Rc<RefCell<SwEventInner>>, String> {
    let runtime = ensure_realm(store, context, scope)?;
    let inner = Rc::new(RefCell::new(SwEventInner::default()));
    {
        let mut rt = runtime.borrow_mut();
        let (ctx, state) = rt.context_and_state();
        let mut all_extra = extra;
        if let Some(build) = build_extra {
            all_extra.extend(build(ctx, state));
        }
        let event_obj = make_sw_event(ctx, state, kind, &inner, all_extra);
        let event_state = Rc::new(RefCell::new(EventState::new(
            kind.to_string(),
            false,
            false,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        crate::events::dispatch_event_at_window_local(ctx, state, &event_state, &event_obj);
    }
    settle_realm(&runtime, &inner);
    store.borrow_mut().save_caches();
    Ok(inner)
}

fn promise_outcome(obj: &JsObject) -> Option<Result<BoaValue, String>> {
    let promise = JsPromise::from_object(obj.clone()).ok()?;
    match promise.state() {
        boa_engine::builtins::promise::PromiseState::Fulfilled(v) => Some(Ok(v)),
        boa_engine::builtins::promise::PromiseState::Rejected(r) => {
            Some(Err(format!("{r:?}")))
        }
        boa_engine::builtins::promise::PromiseState::Pending => None,
    }
}

/// Fetch interception: `Some(result)` when an active SW
/// controls the URL and called respondWith.
pub(crate) fn intercept_fetch(
    store: &SwStoreRc,
    context: &str,
    url: &str,
    method: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
    mode: &str,
    client_id: &str,
    destination: &str,
) -> Option<Result<FetchResult, String>> {
    let scope = match store.borrow().controlling(context, url) {
        Some(r) => r.scope.clone(),
        None => return None,
    };
    let url_owned = url.to_string();
    let method_owned = method.to_string();
    let headers_owned = headers.to_vec();
    let body_owned = body.map(|b| b.to_vec());
    let mode_owned = mode.to_string();
    let destination_owned = destination.to_string();
    let client_owned = client_id.to_string();
    let inner = dispatch_sw_event(
        store,
        context,
        &scope,
        "fetch",
        vec![],
        Some(&move |ctx, state| {
            let data = RequestData {
                url: url_owned.clone(),
                method: method_owned.clone(),
                headers: headers_owned.clone(),
                body: body_owned.clone(),
                used: Cell::new(false),
                body_stream: Cell::new(0),
                mode: mode_owned.clone(),
                credentials: "same-origin".into(),
                cache: "default".into(),
                redirect: "follow".into(),
                referrer: "client".into(),
                referrer_policy: String::new(),
                integrity: String::new(),
                keepalive: false,
                destination: if mode_owned == "navigate" {
                    "document".into()
                } else {
                    destination_owned.clone()
                },
                duplex: None,
                signal_state: None,
                signal_ref_id: 0,
                is_reload_navigation: false,
                is_history_navigation: false,
            };
            let request = build_request_object(data, ctx, state)
                .map(BoaValue::from)
                .unwrap_or_else(|_| BoaValue::undefined());
            vec![
                ("request", request),
                ("clientId", js_str(&client_owned)),
                ("resultingClientId", js_str("")),
                ("preloadResponse", BoaValue::undefined()),
                ("handled", BoaValue::undefined()),
            ]
        }),
    )
    .ok()?;
    let (responded, respond) = {
        let i = inner.borrow();
        (i.responded, i.respond.clone())
    };
    if !responded {
        return None;
    }
    let Some(respond) = respond else {
        return Some(Err("service worker respondWith: not a promise".into()));
    };
    // respondWith may receive a Response directly.
    if let Some(data) = respond.downcast_ref::<ResponseData>() {
        return Some(Ok(FetchResult {
            status: data.status,
            headers: data.headers.clone(),
            body: data.body.clone().unwrap_or_default(),
            final_url: if data.url.is_empty() {
                url.to_string()
            } else {
                data.url.clone()
            },
            redirected: data.redirected,
        }));
    }
    match promise_outcome(&respond) {
        Some(Ok(value)) => {
            let Some(obj) = value.as_object() else {
                return Some(Err(
                    "service worker respondWith resolved to a non-Response".into(),
                ));
            };
            let Some(data) = obj.downcast_ref::<ResponseData>() else {
                return Some(Err(
                    "service worker respondWith resolved to a non-Response".into(),
                ));
            };
            Some(Ok(FetchResult {
                status: data.status,
                headers: data.headers.clone(),
                body: data.body.clone().unwrap_or_default(),
                final_url: if data.url.is_empty() {
                    url.to_string()
                } else {
                    data.url.clone()
                },
                redirected: data.redirected,
            }))
        }
        Some(Err(e)) => Some(Err(format!("service worker fetch failed: {e}"))),
        None => Some(Err("service worker respondWith did not settle".into())),
    }
}

// ---------- registration lifecycle ----------

fn fetch_script(
    store: &SwStoreRc,
    script_url: &str,
) -> Result<String, String> {
    let network = store
        .borrow()
        .network
        .clone()
        .ok_or_else(|| "service worker: no network hook".to_string())?;
    // Always fresh: revalidate the script on every check.
    let headers = vec![("cache-control".to_string(), "no-cache".to_string())];
    let result = network(
        script_url,
        "GET",
        &headers,
        None,
        veyra_core::CredentialsMode::SameOrigin,
    )?;
    if !(200..300).contains(&result.status) {
        return Err(format!(
            "service worker script fetch failed: HTTP {}",
            result.status
        ));
    }
    String::from_utf8(result.body)
        .map_err(|_| "service worker script is not UTF-8".to_string())
}

fn activate(
    store: &SwStoreRc,
    context: &str,
    scope: &str,
    source: String,
) {
    {
        let mut s = store.borrow_mut();
        if let Some(reg) = s.registration_mut(context, scope) {
            reg.script_source = source;
            reg.waiting_source = None;
            reg.state = SwState::Active;
        }
        s.skip_waiting.remove(scope);
        s.page_events.push((
            context.to_string(),
            scope.to_string(),
            "controllerchange".into(),
        ));
        s.save_registrations();
    }
    drop_realm(store, context, scope);
    let _ = dispatch_sw_event(store, context, scope, "activate", vec![], None);
    store.borrow_mut().save_caches();
}

/// Register (or update-check) a service worker. Returns scope.
pub(crate) fn register(
    store: &SwStoreRc,
    context: &str,
    doc_url: &str,
    script_url: &str,
    scope_opt: Option<&str>,
    update_via_cache: &str,
) -> Result<String, String> {
    let origin = origin_of(doc_url).ok_or("service worker requires an http(s) origin")?;
    if origin_of(script_url).as_deref() != Some(origin.as_str()) {
        return Err("service worker script must be same-origin".into());
    }
    // Default scope: script's directory. Explicit scope must
    // be within the script's directory (no Service-Worker-
    // Allowed widening in tier 1).
    let script_dir = script_url
        .rsplit_once('/')
        .map(|(d, _)| format!("{d}/"))
        .unwrap_or_else(|| format!("{origin}/"));
    let scope = scope_opt.unwrap_or(&script_dir).to_string();
    if !scope.starts_with(&origin) || !script_dir.starts_with(&scope) && !scope.starts_with(&script_dir) {
        // scope wider than script dir is rejected below
        if !scope.starts_with(&script_dir) && script_dir != scope {
            return Err(format!(
                "service worker scope {scope} is not under the script path"
            ));
        }
    }
    if scope.len() < script_dir.len() {
        return Err(format!(
            "service worker scope {scope} is wider than the script directory"
        ));
    }
    let source = fetch_script(store, script_url)?;
    let existing = store
        .borrow()
        .registration(context, &scope)
        .cloned();
    match existing {
        None => {
            store.borrow_mut().registrations.push(SwRegistration {
                context: context.to_string(),
                origin: origin.clone(),
                scope: scope.clone(),
                script_url: script_url.to_string(),
                script_source: source,
                state: SwState::Installing,
                waiting_source: None,
                update_via_cache: update_via_cache.to_string(),
            });
            store.borrow_mut().save_registrations();
            let _ = dispatch_sw_event(store, context, &scope, "install", vec![], None);
            let src = store
                .borrow()
                .registration(context, &scope)
                .map(|r| r.script_source.clone())
                .unwrap_or_default();
            activate(store, context, &scope, src);
        }
        Some(reg) => {
            if reg.script_source == source && reg.script_url == script_url {
                // Byte-identical: no update. Ensure realm exists.
                let _ = ensure_realm(store, context, &scope);
            } else {
                // Update found: install the new worker; it
                // waits unless skipWaiting / no active worker.
                {
                    let mut s = store.borrow_mut();
                    if let Some(r) = s.registration_mut(context, &scope) {
                        r.waiting_source = Some(source.clone());
                        r.script_url = script_url.to_string();
                    }
                    s.page_events.push((
                        context.to_string(),
                        scope.clone(),
                        "updatefound".into(),
                    ));
                    s.save_registrations();
                }
                // Install event runs in a realm over the new
                // source: temporarily swap, dispatch, restore.
                let old_source = reg.script_source.clone();
                {
                    let mut s = store.borrow_mut();
                    if let Some(r) = s.registration_mut(context, &scope) {
                        r.script_source = source.clone();
                    }
                }
                drop_realm(store, context, &scope);
                let _ = dispatch_sw_event(store, context, &scope, "install", vec![], None);
                let skip = store.borrow().skip_waiting.contains(&scope);
                if skip {
                    activate(store, context, &scope, source);
                } else {
                    {
                        let mut s = store.borrow_mut();
                        if let Some(r) = s.registration_mut(context, &scope) {
                            r.script_source = old_source;
                            r.state = SwState::Active;
                        }
                        s.save_registrations();
                    }
                    drop_realm(store, context, &scope);
                }
            }
        }
    }
    Ok(scope)
}

pub(crate) fn unregister(store: &SwStoreRc, context: &str, scope: &str) -> bool {
    let removed = {
        let mut s = store.borrow_mut();
        let before = s.registrations.len();
        s.registrations
            .retain(|r| !(r.context == context && r.scope == scope));
        let removed = s.registrations.len() != before;
        if removed {
            s.save_registrations();
        }
        removed
    };
    if removed {
        drop_realm(store, context, scope);
    }
    removed
}

/// Drain queued page->SW messages into realms.
pub(crate) fn drain_sw_messages(store: &SwStoreRc) {
    let messages: Vec<_> = std::mem::take(&mut store.borrow_mut().sw_messages);
    for (context, scope, client_id, value) in messages {
        let _ = dispatch_sw_event(
            store,
            &context,
            &scope,
            "message",
            vec![],
            Some(&move |ctx, _state| {
                let data = crate::indexed_db_bindings::idb_value_to_boa(&value, ctx)
                    .unwrap_or_else(|_| BoaValue::undefined());
                let ports = BoaValue::from(JsArray::from_iter(Vec::<BoaValue>::new(), ctx));
                vec![
                    ("data", data),
                    ("origin", js_str("")),
                    ("lastEventId", js_str("")),
                    ("source", BoaValue::null()),
                    ("ports", ports),
                    ("clientId", js_str(&client_id)),
                ]
            }),
        );
    }
}

/// Tick every live realm once (timers/microtasks) + messages.
pub(crate) fn tick_realms(store: &SwStoreRc) {
    drain_sw_messages(store);
    let realms: Vec<_> = REALMS.with(|r| {
        r.borrow()
            .iter()
            .filter(|(k, _)| k.0 == Rc::as_ptr(store) as usize)
            .map(|(_, v)| v.clone())
            .collect()
    });
    for rt in realms {
        rt.borrow_mut().tick(std::time::Instant::now());
    }
    store.borrow_mut().save_caches();
}

// ---------- shared JS object shapes ----------

pub(crate) struct SwObjectData {
    pub kind: String, // container | registration | worker | client
    pub scope: String,
    pub script_url: String,
    pub client_id: String,
    pub listeners: RefCell<HashMap<String, Vec<ListenerEntry>>>,
    pub on_handlers: RefCell<HashMap<String, u64>>,
}
impl JsData for SwObjectData {}
impl Finalize for SwObjectData {}
unsafe impl Trace for SwObjectData {
    custom_trace!(this, _mark, {});
}

fn sw_store_of(state: &Rc<RefCell<HostState>>) -> Option<(SwStoreRc, String, String)> {
    let shared = state.borrow().shared.clone();
    let s = shared.borrow();
    Some((
        s.sw_store.clone()?,
        s.sw_context.clone(),
        s.sw_client_id.clone(),
    ))
}

fn doc_url_of(state: &Rc<RefCell<HostState>>) -> Option<String> {
    state.borrow().shared.borrow().document_url.clone()
}

fn make_sw_object(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    kind: &str,
    scope: &str,
    script_url: &str,
    client_id: &str,
) -> JsObject {
    let obj = ObjectInitializer::with_native_data(
        SwObjectData {
            kind: kind.to_string(),
            scope: scope.to_string(),
            script_url: script_url.to_string(),
            client_id: client_id.to_string(),
            listeners: RefCell::new(HashMap::new()),
            on_handlers: RefCell::new(HashMap::new()),
        },
        ctx,
    )
    .build();
    let tag = match kind {
        "container" => "ServiceWorkerContainer",
        "registration" => "ServiceWorkerRegistration",
        "worker" => "ServiceWorker",
        _ => "Client",
    };
    set_to_string_tag(&obj, tag, ctx);
    install_event_target_methods(&obj, ctx, state);
    obj
}

fn install_event_target_methods(
    obj: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    set_method(obj, ctx, state, "addEventListener", 2, |this, args, state, ctx| {
        let (Some(o), Some(cb)) = (
            this.as_object(),
            args.get(1).and_then(|v| v.as_object()),
        ) else {
            return Ok(BoaValue::undefined());
        };
        let kind = arg_string(args, 0, ctx)?;
        if let Some(data) = o.downcast_ref::<SwObjectData>() {
            let id = crate::bindings::next_ref_id(state);
            store_in_refs(state, &format!("__cb_{id}"), BoaValue::from(cb.clone()), ctx);
            data.listeners.borrow_mut().entry(kind).or_default().push(
                ListenerEntry {
                    ref_id: id,
                    capture: false,
                    once: false,
                    passive: false,
                    abort_signal: None,
                },
            );
        }
        Ok(BoaValue::undefined())
    });
    set_method(obj, ctx, state, "removeEventListener", 2, |this, args, _s, ctx| {
        let kind = arg_string(args, 0, ctx)?;
        if let Some(obj) = this.as_object() {
            if let Some(data) = obj.downcast_ref::<SwObjectData>() {
                data.listeners.borrow_mut().remove(&kind);
            }
        }
        Ok(BoaValue::undefined())
    });
    set_method(obj, ctx, state, "dispatchEvent", 1, |_t, _a, _s, _c| {
        Ok(js_bool(true))
    });
}

fn define_on_handler(
    obj: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &str,
) {
    let event = name.trim_start_matches("on").to_string();
    let ev_get = event.clone();
    let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _a, state, ctx| {
        let Some(obj) = this.as_object() else { return Ok(BoaValue::null()) };
        let Some(data) = obj.downcast_ref::<SwObjectData>() else {
            return Ok(BoaValue::null());
        };
        let id = data.on_handlers.borrow().get(&ev_get).copied();
        match id {
            Some(id) => Ok(get_from_refs(state, &format!("__cb_{id}"), ctx)
                .unwrap_or_else(BoaValue::null)),
            None => Ok(BoaValue::null()),
        }
    });
    let ev_set = event;
    let set = native_fn(ctx, &format!("set {name}"), 1, state, move |this, args, state, ctx| {
        let Some(obj) = this.as_object() else { return Ok(BoaValue::undefined()) };
        let Some(data) = obj.downcast_ref::<SwObjectData>() else {
            return Ok(BoaValue::undefined());
        };
        match args.first().and_then(|v| v.as_object()) {
            Some(cb) => {
                let id = crate::bindings::next_ref_id(state);
                store_in_refs(state, &format!("__cb_{id}"), BoaValue::from(cb.clone()), ctx);
                data.on_handlers.borrow_mut().insert(ev_set.clone(), id);
            }
            None => {
                data.on_handlers.borrow_mut().remove(&ev_set);
            }
        }
        Ok(BoaValue::undefined())
    });
    let _ = define_accessor(obj, name, Some(get), Some(set), ctx);
}

pub(crate) fn dispatch_on_sw_object(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    obj: &JsObject,
    kind: &str,
    extra: Vec<(&str, BoaValue)>,
) {
    let Some(data) = obj.downcast_ref::<SwObjectData>() else { return };
    let event = ObjectInitializer::new(ctx).build();
    let _ = define_data(&event, "type", js_str(kind), false, true, false, ctx);
    let _ = define_data(&event, "target", BoaValue::from(obj.clone()), false, true, false, ctx);
    let _ = define_data(&event, "isTrusted", js_bool(true), false, true, false, ctx);
    for (k, v) in extra {
        let _ = define_data(&event, k, v, false, true, false, ctx);
    }
    let event_value = BoaValue::from(event);
    let listeners: Vec<ListenerEntry> = data
        .listeners
        .borrow()
        .get(kind)
        .cloned()
        .unwrap_or_default();
    let event_state = Rc::new(RefCell::new(EventState::new(
        kind.to_string(),
        false,
        false,
        false,
    )));
    for entry in &listeners {
        let _ = call_listener_callback(
            ctx,
            state,
            entry,
            &event_state,
            &BoaValue::from(obj.clone()),
            std::slice::from_ref(&event_value),
        );
    }
    let handler_id = data.on_handlers.borrow().get(kind).copied();
    if let Some(id) = handler_id {
        if let Some(cb) = get_from_refs(state, &format!("__cb_{id}"), ctx)
            .and_then(|v| v.as_object())
            .and_then(JsFunction::from_object)
        {
            let _ = cb.call(&BoaValue::from(obj.clone()), &[event_value], ctx);
        }
    }
}

fn worker_object(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    scope: &str,
    script_url: &str,
    worker_state: &str,
) -> JsObject {
    let obj = make_sw_object(ctx, state, "worker", scope, script_url, "");
    let _ = define_data(&obj, "scriptURL", js_str(script_url), false, true, false, ctx);
    let scope_owned = scope.to_string();
    let worker_state = worker_state.to_string();
    let state_get = native_fn(ctx, "get state", 0, state, move |_t, _a, state, _c| {
        if let Some((store, context, _)) = sw_store_of(state) {
            let s = store.borrow();
            if let Some(reg) = s.registration(&context, &scope_owned) {
                if reg.waiting_source.is_some() && worker_state == "waiting" {
                    return Ok(js_str("installed"));
                }
                return Ok(js_str(reg.state.as_str()));
            }
        }
        Ok(js_str("redundant"))
    });
    let _ = define_accessor(&obj, "state", Some(state_get), None, ctx);
    define_on_handler(&obj, ctx, state, "onstatechange");
    let scope_pm = scope.to_string();
    set_method(&obj, ctx, state, "postMessage", 1, move |_t, args, state, ctx| {
        let Some((store, context, client_id)) = sw_store_of(state) else {
            return Ok(BoaValue::undefined());
        };
        let value = match args.first() {
            Some(v) => crate::indexed_db_bindings::clone_js_value(v, ctx)
                .unwrap_or(IdbValue::Null),
            None => IdbValue::Null,
        };
        store
            .borrow_mut()
            .sw_messages
            .push((context, scope_pm.clone(), client_id, value));
        drain_sw_messages(&store);
        Ok(BoaValue::undefined())
    });
    obj
}

fn registration_object(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    scope: &str,
) -> JsObject {
    // Cache per scope so updatefound listeners survive.
    let cache_key = format!("__sw_reg_{scope}");
    if let Some(existing) = get_from_refs(state, &cache_key, ctx).and_then(|v| v.as_object()) {
        return existing;
    }
    let obj = make_sw_object(ctx, state, "registration", scope, "", "");
    let _ = define_data(&obj, "scope", js_str(scope), false, true, false, ctx);
    for (name, which) in [
        ("installing", "installing"),
        ("waiting", "waiting"),
        ("active", "active"),
    ] {
        let scope_owned = scope.to_string();
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |_t, _a, state, ctx| {
            let Some((store, context, _)) = sw_store_of(state) else {
                return Ok(BoaValue::null());
            };
            let reg = store.borrow().registration(&context, &scope_owned).cloned();
            let Some(reg) = reg else { return Ok(BoaValue::null()) };
            let present = match which {
                "installing" => reg.state == SwState::Installing,
                "waiting" => reg.waiting_source.is_some(),
                _ => reg.state == SwState::Active,
            };
            if present {
                Ok(BoaValue::from(worker_object(
                    ctx,
                    state,
                    &scope_owned,
                    &reg.script_url,
                    which,
                )))
            } else {
                Ok(BoaValue::null())
            }
        });
        let _ = define_accessor(&obj, name, Some(get), None, ctx);
    }
    // Honest absent surfaces.
    for name in ["pushManager", "sync", "periodicSync", "navigationPreload", "cookies"] {
        let _ = define_data(&obj, name, BoaValue::undefined(), false, true, false, ctx);
    }
    define_on_handler(&obj, ctx, state, "onupdatefound");
    let scope_upd = scope.to_string();
    set_method(&obj, ctx, state, "update", 0, move |_t, _a, state, ctx| {
        let (Some((store, context, _)), Some(doc)) = (sw_store_of(state), doc_url_of(state))
        else {
            return reject_type_error(ctx, "service worker unavailable");
        };
        let reg = store.borrow().registration(&context, &scope_upd).cloned();
        let Some(reg) = reg else {
            return reject_dom_exception(ctx, "InvalidStateError", "registration gone");
        };
        match register(&store, &context, &doc, &reg.script_url, Some(&scope_upd), &reg.update_via_cache) {
            Ok(_) => promise_resolve(ctx, BoaValue::undefined()),
            Err(e) => reject_type_error(ctx, &e),
        }
    });
    let scope_un = scope.to_string();
    set_method(&obj, ctx, state, "unregister", 0, move |_t, _a, state, ctx| {
        let Some((store, context, _)) = sw_store_of(state) else {
            return promise_resolve(ctx, js_bool(false));
        };
        promise_resolve(ctx, js_bool(unregister(&store, &context, &scope_un)))
    });
    store_in_refs(state, &cache_key, BoaValue::from(obj.clone()), ctx);
    obj
}

/// `navigator.serviceWorker` container (page realm).
pub(crate) fn install_container(
    nav: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let container = make_sw_object(ctx, state, "container", "", "", "");
    define_on_handler(&container, ctx, state, "oncontrollerchange");
    define_on_handler(&container, ctx, state, "onmessage");
    define_on_handler(&container, ctx, state, "onmessageerror");

    let controller_get = native_fn(ctx, "get controller", 0, state, |_t, _a, state, ctx| {
        let (Some((store, context, _)), Some(doc)) = (sw_store_of(state), doc_url_of(state))
        else {
            return Ok(BoaValue::null());
        };
        let reg = store.borrow().controlling(&context, &doc).cloned();
        match reg {
            Some(reg) => Ok(BoaValue::from(worker_object(
                ctx,
                state,
                &reg.scope,
                &reg.script_url,
                "active",
            ))),
            None => Ok(BoaValue::null()),
        }
    });
    let _ = define_accessor(&container, "controller", Some(controller_get), None, ctx);

    let ready_get = native_fn(ctx, "get ready", 0, state, |_t, _a, state, ctx| {
        let (Some((store, context, _)), Some(doc)) = (sw_store_of(state), doc_url_of(state))
        else {
            return reject_type_error(ctx, "service worker unavailable");
        };
        let reg = store
            .borrow()
            .registrations
            .iter()
            .filter(|r| r.context == context && doc.starts_with(&r.scope))
            .max_by_key(|r| r.scope.len())
            .cloned();
        match reg {
            Some(reg) => {
                let obj = registration_object(ctx, state, &reg.scope);
                promise_resolve(ctx, BoaValue::from(obj))
            }
            None => {
                // Never resolves in spec until a registration
                // exists; tier 1 resolves with a fresh check on
                // each read is wrong, so return a pending
                // promise.
                let promise = ctx
                    .eval(boa_engine::Source::from_bytes("new Promise(()=>{})"))
                    .unwrap_or_else(|_| BoaValue::undefined());
                Ok(promise)
            }
        }
    });
    let _ = define_accessor(&container, "ready", Some(ready_get), None, ctx);

    set_method(&container, ctx, state, "register", 1, |_t, args, state, ctx| {
        let (Some((store, context, _)), Some(doc)) = (sw_store_of(state), doc_url_of(state))
        else {
            return reject_type_error(ctx, "service worker unavailable in this realm");
        };
        let script_arg = arg_string(args, 0, ctx)?;
        let Some(script) = resolve_url_input(&script_arg, None, state) else {
            return reject_type_error(ctx, "service worker script URL invalid");
        };
        let mut scope_opt: Option<String> = None;
        let mut update_via_cache = "imports".to_string();
        if let Some(opts) = args.get(1).and_then(|v| v.as_object()) {
            let ty = opts.get(js_string!("type"), ctx)?;
            if !ty.is_undefined() && ty.to_string(ctx)?.to_std_string_lossy() == "module" {
                return reject_type_error(ctx, "module service workers are not supported");
            }
            let sc = opts.get(js_string!("scope"), ctx)?;
            if !sc.is_undefined() {
                let sc_str = sc.to_string(ctx)?.to_std_string_lossy();
                scope_opt = resolve_url_input(&sc_str, None, state)
                    .map(|u| u.to_display());
            }
            let uvc = opts.get(js_string!("updateViaCache"), ctx)?;
            if !uvc.is_undefined() {
                update_via_cache = uvc.to_string(ctx)?.to_std_string_lossy();
            }
        }
        match register(
            &store,
            &context,
            &doc,
            &script.to_display(),
            scope_opt.as_deref(),
            &update_via_cache,
        ) {
            Ok(scope) => {
                let obj = registration_object(ctx, state, &scope);
                promise_resolve(ctx, BoaValue::from(obj))
            }
            Err(e) => reject_type_error(ctx, &e),
        }
    });
    set_method(&container, ctx, state, "getRegistration", 0, |_t, args, state, ctx| {
        let (Some((store, context, _)), Some(doc)) = (sw_store_of(state), doc_url_of(state))
        else {
            return promise_resolve(ctx, BoaValue::undefined());
        };
        let url = match args.first() {
            Some(v) if !v.is_undefined() => {
                let s = v.to_string(ctx)?.to_std_string_lossy();
                resolve_url_input(&s, None, state)
                    .map(|u| u.to_display())
                    .unwrap_or(doc.clone())
            }
            _ => doc.clone(),
        };
        let reg = store
            .borrow()
            .registrations
            .iter()
            .filter(|r| r.context == context && url.starts_with(&r.scope))
            .max_by_key(|r| r.scope.len())
            .cloned();
        match reg {
            Some(reg) => {
                let obj = BoaValue::from(registration_object(ctx, state, &reg.scope));
                promise_resolve(ctx, obj)
            }
            None => promise_resolve(ctx, BoaValue::undefined()),
        }
    });
    set_method(&container, ctx, state, "getRegistrations", 0, |_t, _a, state, ctx| {
        let Some((store, context, _)) = sw_store_of(state) else {
            let empty = BoaValue::from(JsArray::from_iter(Vec::<BoaValue>::new(), ctx));
            return promise_resolve(ctx, empty);
        };
        let scopes: Vec<String> = store
            .borrow()
            .registrations
            .iter()
            .filter(|r| r.context == context)
            .map(|r| r.scope.clone())
            .collect();
        let objs: Vec<BoaValue> = scopes
            .iter()
            .map(|s| BoaValue::from(registration_object(ctx, state, s)))
            .collect();
        let arr = BoaValue::from(JsArray::from_iter(objs, ctx));
        promise_resolve(ctx, arr)
    });
    set_method(&container, ctx, state, "startMessages", 0, |_t, _a, _s, _c| {
        Ok(BoaValue::undefined())
    });

    store_in_refs(state, "__sw_container", BoaValue::from(container.clone()), ctx);
    let get = native_fn(ctx, "get serviceWorker", 0, state, |_t, _a, state, ctx| {
        Ok(get_from_refs(state, "__sw_container", ctx).unwrap_or_else(BoaValue::undefined))
    });
    define_accessor(nav, "serviceWorker", Some(get), None, ctx)
}

/// Deliver queued page-side events + SW->page messages.
pub(crate) fn drain_page_events(ctx: &mut Context, state: &Rc<RefCell<HostState>>) {
    let Some((store, context, client_id)) = sw_store_of(state) else { return };
    let doc = doc_url_of(state).unwrap_or_default();
    let events: Vec<_> = {
        let mut s = store.borrow_mut();
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut s.page_events)
            .into_iter()
            .partition(|(c, scope, _)| c == &context && doc.starts_with(scope));
        s.page_events = rest;
        mine
    };
    let container = get_from_refs(state, "__sw_container", ctx).and_then(|v| v.as_object());
    for (_, scope, kind) in events {
        match kind.as_str() {
            "controllerchange" => {
                if let Some(c) = &container {
                    dispatch_on_sw_object(ctx, state, c, "controllerchange", vec![]);
                }
            }
            "updatefound" => {
                let reg = registration_object(ctx, state, &scope);
                dispatch_on_sw_object(ctx, state, &reg, "updatefound", vec![]);
            }
            _ => {}
        }
    }
    let messages: Vec<_> = {
        let mut s = store.borrow_mut();
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut s.client_messages)
            .into_iter()
            .partition(|(id, _)| id.is_empty() || id == &client_id);
        s.client_messages = rest;
        mine
    };
    if let Some(c) = &container {
        for (_, value) in messages {
            let data = crate::indexed_db_bindings::idb_value_to_boa(&value, ctx)
                .unwrap_or_else(|_| BoaValue::undefined());
            let ports = BoaValue::from(JsArray::from_iter(Vec::<BoaValue>::new(), ctx));
            dispatch_on_sw_object(
                ctx,
                state,
                c,
                "message",
                vec![
                    ("data", data),
                    ("origin", js_str(origin_of(&doc).as_deref().unwrap_or(""))),
                    ("lastEventId", js_str("")),
                    ("source", BoaValue::null()),
                    ("ports", ports),
                ],
            );
        }
    }
}

// ---------- SW realm globals ----------

fn client_object(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    id: &str,
    url: &str,
) -> JsObject {
    let obj = make_sw_object(ctx, state, "client", "", "", id);
    let _ = define_data(&obj, "id", js_str(id), false, true, false, ctx);
    let _ = define_data(&obj, "url", js_str(url), false, true, false, ctx);
    let _ = define_data(&obj, "type", js_str("window"), false, true, false, ctx);
    let _ = define_data(&obj, "frameType", js_str("top-level"), false, true, false, ctx);
    let _ = define_data(&obj, "focused", js_bool(true), false, true, false, ctx);
    let _ = define_data(&obj, "visibilityState", js_str("visible"), false, true, false, ctx);
    let id_pm = id.to_string();
    set_method(&obj, ctx, state, "postMessage", 1, move |_t, args, state, ctx| {
        let Some((store, _, _)) = sw_store_of(state) else {
            return Ok(BoaValue::undefined());
        };
        let value = match args.first() {
            Some(v) => crate::indexed_db_bindings::clone_js_value(v, ctx)
                .unwrap_or(IdbValue::Null),
            None => IdbValue::Null,
        };
        store.borrow_mut().client_messages.push((id_pm.clone(), value));
        Ok(BoaValue::undefined())
    });
    set_method(&obj, ctx, state, "focus", 0, |this, _a, _s, ctx| {
        promise_resolve(ctx, this.clone())
    });
    set_method(&obj, ctx, state, "navigate", 1, |_t, _a, _s, ctx| {
        reject_type_error(ctx, "client.navigate is not supported in tier 1")
    });
    obj
}

/// Extra globals for the SW realm, installed after the
/// worker globals (fetch/Request/Response/caches are
/// installed by the runtime constructor).
pub(crate) fn install_sw_globals(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    scope: &str,
    script_url: &str,
) -> Result<(), JsError> {
    let global = ctx.global_object();
    // registration
    let reg = registration_object(ctx, state, scope);
    let _ = global.set(js_string!("registration"), reg, false, ctx);
    // location (WorkerLocation shape, plain data)
    let location = ObjectInitializer::new(ctx).build();
    let _ = define_data(&location, "href", js_str(script_url), false, true, false, ctx);
    let _ = define_data(
        &location,
        "origin",
        js_str(origin_of(script_url).as_deref().unwrap_or("")),
        false,
        true,
        false,
        ctx,
    );
    set_to_string_tag(&location, "WorkerLocation", ctx);
    let _ = global.set(js_string!("location"), location, false, ctx);
    // on* handlers for lifecycle events
    for name in ["oninstall", "onactivate", "onfetch", "onmessage"] {
        define_on_handler(&global, ctx, state, name);
    }
    // skipWaiting
    let scope_skip = scope.to_string();
    set_method(&global, ctx, state, "skipWaiting", 0, move |_t, _a, state, ctx| {
        if let Some((store, context, _)) = sw_store_of(state) {
            let waiting = store
                .borrow()
                .registration(&context, &scope_skip)
                .and_then(|r| r.waiting_source.clone());
            match waiting {
                Some(source) => {
                    // Activation is deferred to the register
                    // flow when called during install; when
                    // called later (message), activate now.
                    store.borrow_mut().skip_waiting.insert(scope_skip.clone());
                    let installing = store
                        .borrow()
                        .registration(&context, &scope_skip)
                        .map(|r| r.state == SwState::Installing)
                        .unwrap_or(false);
                    if !installing {
                        activate(&store, &context, &scope_skip, source);
                    }
                }
                None => {
                    store.borrow_mut().skip_waiting.insert(scope_skip.clone());
                }
            }
        }
        promise_resolve(ctx, BoaValue::undefined())
    });
    // clients
    let clients = ObjectInitializer::new(ctx).build();
    set_to_string_tag(&clients, "Clients", ctx);
    let scope_match = scope.to_string();
    set_method(&clients, ctx, state, "matchAll", 0, move |_t, _a, state, ctx| {
        let Some((store, context, _)) = sw_store_of(state) else {
            let empty = BoaValue::from(JsArray::from_iter(Vec::<BoaValue>::new(), ctx));
            return promise_resolve(ctx, empty);
        };
        let list: Vec<(String, String)> = store
            .borrow()
            .clients
            .iter()
            .filter(|c| c.context == context && c.url.starts_with(&scope_match))
            .map(|c| (c.id.clone(), c.url.clone()))
            .collect();
        let objs: Vec<BoaValue> = list
            .iter()
            .map(|(id, url)| BoaValue::from(client_object(ctx, state, id, url)))
            .collect();
        let arr = BoaValue::from(JsArray::from_iter(objs, ctx));
        promise_resolve(ctx, arr)
    });
    set_method(&clients, ctx, state, "get", 1, |_t, args, state, ctx| {
        let id = arg_string(args, 0, ctx)?;
        let Some((store, context, _)) = sw_store_of(state) else {
            return promise_resolve(ctx, BoaValue::undefined());
        };
        let found = store
            .borrow()
            .clients
            .iter()
            .find(|c| c.context == context && c.id == id)
            .map(|c| (c.id.clone(), c.url.clone()));
        match found {
            Some((id, url)) => {
                let obj = BoaValue::from(client_object(ctx, state, &id, &url));
                promise_resolve(ctx, obj)
            }
            None => promise_resolve(ctx, BoaValue::undefined()),
        }
    });
    set_method(&clients, ctx, state, "claim", 0, |_t, _a, state, ctx| {
        if let Some((store, context, _)) = sw_store_of(state) {
            let scope = state.borrow().shared.borrow().sw_scope.clone();
            store.borrow_mut().page_events.push((
                context,
                scope,
                "controllerchange".into(),
            ));
        }
        promise_resolve(ctx, BoaValue::undefined())
    });
    set_method(&clients, ctx, state, "openWindow", 1, |_t, _a, _s, ctx| {
        reject_type_error(ctx, "clients.openWindow is not supported in tier 1")
    });
    let _ = global.set(js_string!("clients"), clients, false, ctx);
    // importScripts: synchronous, same-origin, via network.
    set_method(&global, ctx, state, "importScripts", 1, |_t, args, state, ctx| {
        let Some((store, _, _)) = sw_store_of(state) else {
            return Err(type_error("importScripts unavailable"));
        };
        for arg in args {
            let s = arg.to_string(ctx)?.to_std_string_lossy();
            let Some(url) = resolve_url_input(&s, None, state) else {
                return Err(type_error("importScripts: invalid URL"));
            };
            let source = fetch_script(&store, &url.to_display())
                .map_err(|e| type_error(&e))?;
            ctx.eval(boa_engine::Source::from_bytes(&source))?;
        }
        Ok(BoaValue::undefined())
    });
    Ok(())
}
