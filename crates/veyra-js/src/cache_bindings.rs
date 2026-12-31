//! Cache Storage Tier 1 (M261): window realm only,
//! in-memory, partitioned by (browser context, origin)
//! through the engine hook (the M51 IDB shape). No service
//! worker, no fetch interception, no disk persistence, no
//! worker realm — `caches` is a storage API here, NOT a
//! PWA/offline claim. Quota is a fixed per-origin budget;
//! opaque responses count body + fixed padding (Chrome's
//! anti-probing shape, labelled approximation).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use boa_engine::object::builtins::{JsArray, JsFunction};
use boa_engine::object::{FunctionObjectBuilder, ObjectInitializer};
use boa_engine::{
    js_string, Context, JsData, JsError as BoaError, JsObject, JsValue as BoaValue,
};
use boa_gc::{custom_trace, Finalize, Trace};

use crate::bindings::{
    build_response_object, define_accessor_full, define_data, get_from_refs, is_secure_context,
    js_bool, js_str, make_native, native_fn, promise_reject, promise_resolve, reject_dom_exception,
    reject_type_error, set_method, set_to_string_tag, store_in_refs, type_error, ResponseData,
};
use crate::headers::HeadersGuard;
use crate::request_bindings::{build_request_object, construct_request, RequestData};
use crate::runtime::{boa_error_to_js, HostState, JsError};
use crate::cache_storage::*;
use crate::storage::origin_of;

// ---------- JS object payloads ----------

pub(crate) struct CacheObjectData {
    storage: Rc<RefCell<CacheStorageData>>,
    cache: Rc<RefCell<CacheData>>,
}
impl JsData for CacheObjectData {}
impl Finalize for CacheObjectData {}
unsafe impl Trace for CacheObjectData {
    custom_trace!(this, _mark, {});
}

pub(crate) struct CacheStorageObjectData {
    // Resolved per call from the current document origin,
    // so navigation to another origin sees its own partition.
    _marker: Cell<()>,
}
impl JsData for CacheStorageObjectData {}
impl Finalize for CacheStorageObjectData {}
unsafe impl Trace for CacheStorageObjectData {
    custom_trace!(this, _mark, {});
}

fn mark_sw_dirty(state: &Rc<RefCell<HostState>>) {
    if let Some(store) = state.borrow().shared.borrow().sw_store.clone() {
        store.borrow_mut().mark_caches_dirty();
    }
}

fn current_storage(
    state: &Rc<RefCell<HostState>>,
) -> Result<Rc<RefCell<CacheStorageData>>, String> {
    let shared = state.borrow().shared.clone();
    let (hook, doc_url) = {
        let s = shared.borrow();
        (s.cache_hook.clone(), s.document_url.clone())
    };
    let Some(hook) = hook else {
        return Err("Cache Storage is not available in this realm".into());
    };
    let origin = doc_url
        .as_deref()
        .and_then(origin_of)
        .ok_or_else(|| "Cache Storage requires an http(s) origin".to_string())?;
    Ok(hook(&origin))
}

fn parse_request_arg(
    arg: Option<&BoaValue>,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<StoredRequest, String> {
    let Some(arg) = arg else {
        return Err("request argument is required".into());
    };
    if let Some(obj) = arg.as_object() {
        if let Some(data) = obj.downcast_ref::<RequestData>() {
            return Ok(StoredRequest {
                url: data.url.clone(),
                method: data.method.clone(),
                headers: data.headers.clone(),
            });
        }
    }
    let data = construct_request(arg, None, ctx, state)?;
    Ok(StoredRequest {
        url: data.url,
        method: data.method,
        headers: data.headers,
    })
}

fn parse_response_arg(arg: Option<&BoaValue>) -> Result<StoredResponse, String> {
    let Some(obj) = arg.and_then(|v| v.as_object()) else {
        return Err("response argument is required".into());
    };
    let Some(data) = obj.downcast_ref::<ResponseData>() else {
        return Err("response argument is not a Response".into());
    };
    if data.used.get() {
        return Err("Cache.put: response body is already used".into());
    }
    let resp = StoredResponse {
        status: data.status,
        status_text: data.status_text.clone(),
        url: data.url.clone(),
        response_type: data.response_type.clone(),
        redirected: data.redirected,
        headers: data.headers.clone(),
        body: data.body.clone(),
    };
    if resp.body.is_some() {
        data.used.set(true);
    }
    Ok(resp)
}

fn parse_options(arg: Option<&BoaValue>, ctx: &mut Context) -> MatchOptions {
    let mut opts = MatchOptions::default();
    if let Some(obj) = arg.and_then(|v| v.as_object()) {
        let get = |name: &str, ctx: &mut Context| {
            obj.get(js_string!(name), ctx)
                .map(|v| v.to_boolean())
                .unwrap_or(false)
        };
        opts.ignore_search = get("ignoreSearch", ctx);
        opts.ignore_method = get("ignoreMethod", ctx);
        opts.ignore_vary = get("ignoreVary", ctx);
    }
    opts
}

fn make_response_value(
    resp: &StoredResponse,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let obj = build_response_object(
        resp.body.clone(),
        resp.status,
        Some(&resp.status_text),
        resp.url.clone(),
        &resp.response_type,
        resp.redirected,
        resp.headers.clone(),
        HeadersGuard::Immutable,
        ctx,
        state,
    )?;
    Ok(BoaValue::from(obj))
}

fn make_request_value(
    req: &StoredRequest,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let data = RequestData {
        url: req.url.clone(),
        method: req.method.clone(),
        headers: req.headers.clone(),
        body: None,
        used: Cell::new(false),
        body_stream: Cell::new(0),
        mode: "cors".into(),
        credentials: "same-origin".into(),
        cache: "default".into(),
        redirect: "follow".into(),
        referrer: "client".into(),
        referrer_policy: String::new(),
        integrity: String::new(),
        keepalive: false,
        destination: String::new(),
        duplex: None,
        signal_state: None,
        signal_ref_id: 0,
        is_reload_navigation: false,
        is_history_navigation: false,
    };
    Ok(BoaValue::from(build_request_object(data, ctx, state)?))
}

fn this_cache(this: &BoaValue) -> Result<(Rc<RefCell<CacheStorageData>>, Rc<RefCell<CacheData>>), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-Cache object"));
    };
    let Some(data) = obj.downcast_ref::<CacheObjectData>() else {
        return Err(type_error("method called on a non-Cache object"));
    };
    Ok((data.storage.clone(), data.cache.clone()))
}

fn make_cache_object(
    storage: Rc<RefCell<CacheStorageData>>,
    cache: Rc<RefCell<CacheData>>,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<JsObject, BoaError> {
    let proto = get_from_refs(state, "__cache_proto", ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("Cache prototype not installed"))?;
    Ok(ObjectInitializer::with_native_data_and_proto(
        CacheObjectData { storage, cache },
        proto,
        ctx,
    )
    .build())
}

fn reject_batch(ctx: &mut Context, err: (bool, String)) -> Result<BoaValue, BoaError> {
    if err.0 {
        reject_dom_exception(ctx, "QuotaExceededError", &err.1)
    } else {
        reject_type_error(ctx, &err.1)
    }
}

const ADD_JS: &str = r#"
(function (proto, putBatch) {
  proto.add = async function (request) {
    const response = await fetch(request);
    if (response.status !== 0 && !response.ok) {
      throw new TypeError('Cache.add: response status ' + response.status + ' is not ok');
    }
    await this.put(request, response);
  };
  proto.addAll = async function (requests) {
    const pairs = [];
    for (const request of requests) {
      const response = await fetch(request);
      if (response.status !== 0 && !response.ok) {
        throw new TypeError('Cache.addAll: response status ' + response.status + ' is not ok');
      }
      pairs.push([request, response]);
    }
    await putBatch(this, pairs);
  };
})
"#;

fn illegal_ctor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &str,
    proto: JsObject,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, |_this, _args, _state, _ctx| {
        Err(type_error("Illegal constructor"))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name(name.to_string())
        .length(0)
        .constructor(true)
        .build();
    if let Some(obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = define_data(&obj, "prototype", BoaValue::from(proto.clone()), false, false, false, ctx);
    }
    let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    set_to_string_tag(&proto, name, ctx);
    Ok(ctor)
}

pub(crate) fn install_caches(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // ---- Cache prototype ----
    let cache_proto = JsObject::with_object_proto(ctx.intrinsics());
    set_method(&cache_proto, ctx, state, "match", 1, |this, args, state, ctx| {
        let (_s, cache) = this_cache(this)?;
        let query = match parse_request_arg(args.first(), state, ctx) {
            Ok(q) => q,
            Err(m) => return reject_type_error(ctx, &m),
        };
        let opts = parse_options(args.get(1), ctx);
        let found = cache
            .borrow()
            .entries
            .iter()
            .find(|e| entry_matches(e, &query, opts))
            .map(|e| e.response.clone());
        match found {
            Some(resp) => { let v = make_response_value(&resp, state, ctx)?; promise_resolve(ctx, v) }
            None => promise_resolve(ctx, BoaValue::undefined()),
        }
    });
    set_method(&cache_proto, ctx, state, "matchAll", 0, |this, args, state, ctx| {
        let (_s, cache) = this_cache(this)?;
        let opts = parse_options(args.get(1), ctx);
        let query = if args.first().is_some_and(|v| !v.is_undefined()) {
            match parse_request_arg(args.first(), state, ctx) {
                Ok(q) => Some(q),
                Err(m) => return reject_type_error(ctx, &m),
            }
        } else {
            None
        };
        let mut out = Vec::new();
        for e in &cache.borrow().entries {
            if query.as_ref().is_none_or(|q| entry_matches(e, q, opts)) {
                out.push(make_response_value(&e.response, state, ctx)?);
            }
        }
        { let v = BoaValue::from(JsArray::from_iter(out, ctx)); promise_resolve(ctx, v) }
    });
    set_method(&cache_proto, ctx, state, "put", 2, |this, args, state, ctx| {
        let (storage, cache) = this_cache(this)?;
        let req = match parse_request_arg(args.first(), state, ctx) {
            Ok(q) => q,
            Err(m) => return reject_type_error(ctx, &m),
        };
        let resp = match parse_response_arg(args.get(1)) {
            Ok(r) => r,
            Err(m) => return reject_type_error(ctx, &m),
        };
        match batch_put(&storage, &cache, vec![(req, resp)]) {
            Ok(()) => { mark_sw_dirty(state); promise_resolve(ctx, BoaValue::undefined()) }
            Err(e) => reject_batch(ctx, e),
        }
    });
    set_method(&cache_proto, ctx, state, "delete", 1, |this, args, state, ctx| {
        let (_s, cache) = this_cache(this)?;
        let query = match parse_request_arg(args.first(), state, ctx) {
            Ok(q) => q,
            Err(m) => return reject_type_error(ctx, &m),
        };
        let opts = parse_options(args.get(1), ctx);
        let mut c = cache.borrow_mut();
        let before = c.entries.len();
        c.entries.retain(|e| !entry_matches(e, &query, opts));
        let changed = c.entries.len() != before;
        drop(c);
        if changed { mark_sw_dirty(state); }
        promise_resolve(ctx, js_bool(changed))
    });
    set_method(&cache_proto, ctx, state, "keys", 0, |this, args, state, ctx| {
        let (_s, cache) = this_cache(this)?;
        let opts = parse_options(args.get(1), ctx);
        let query = if args.first().is_some_and(|v| !v.is_undefined()) {
            match parse_request_arg(args.first(), state, ctx) {
                Ok(q) => Some(q),
                Err(m) => return reject_type_error(ctx, &m),
            }
        } else {
            None
        };
        let mut out = Vec::new();
        for e in &cache.borrow().entries {
            if query.as_ref().is_none_or(|q| entry_matches(e, q, opts)) {
                out.push(make_request_value(&e.request, state, ctx)?);
            }
        }
        { let v = BoaValue::from(JsArray::from_iter(out, ctx)); promise_resolve(ctx, v) }
    });
    // add/addAll via JS (fetch chaining); putBatch is the
    // atomic native half.
    let put_batch = native_fn(ctx, "putBatch", 2, state, |_this, args, state, ctx| {
        let Some(cache_val) = args.first() else {
            return reject_type_error(ctx, "putBatch requires a cache");
        };
        let (storage, cache) = this_cache(cache_val)?;
        let Some(pairs_obj) = args.get(1).and_then(|v| v.as_object()) else {
            return reject_type_error(ctx, "putBatch requires pairs");
        };
        let len = pairs_obj
            .get(js_string!("length"), ctx)?
            .to_number(ctx)? as usize;
        let mut pairs = Vec::new();
        for i in 0..len {
            let pair = pairs_obj.get(i as u32, ctx)?;
            let Some(pair_obj) = pair.as_object() else {
                return reject_type_error(ctx, "putBatch pair is not an array");
            };
            let req_val = pair_obj.get(0u32, ctx)?;
            let resp_val = pair_obj.get(1u32, ctx)?;
            let req = match parse_request_arg(Some(&req_val), state, ctx) {
                Ok(q) => q,
                Err(m) => return reject_type_error(ctx, &m),
            };
            let resp = match parse_response_arg(Some(&resp_val)) {
                Ok(r) => r,
                Err(m) => return reject_type_error(ctx, &m),
            };
            pairs.push((req, resp));
        }
        match batch_put(&storage, &cache, pairs) {
            Ok(()) => { mark_sw_dirty(state); promise_resolve(ctx, BoaValue::undefined()) }
            Err(e) => reject_batch(ctx, e),
        }
    });
    let installer = ctx
        .eval(boa_engine::Source::from_bytes(ADD_JS))
        .map_err(|e| boa_error_to_js(&e, None))?;
    if let Some(f) = installer.as_object().and_then(JsFunction::from_object) {
        f.call(
            &BoaValue::undefined(),
            &[BoaValue::from(cache_proto.clone()), BoaValue::from(put_batch)],
            ctx,
        )
        .map_err(|e| boa_error_to_js(&e, None))?;
    }
    store_in_refs(state, "__cache_proto", BoaValue::from(cache_proto.clone()), ctx);
    let cache_ctor = illegal_ctor(ctx, state, "Cache", cache_proto)?;

    // ---- CacheStorage prototype ----
    let storage_proto = JsObject::with_object_proto(ctx.intrinsics());
    set_method(&storage_proto, ctx, state, "open", 1, |_this, args, state, ctx| {
        let storage = match current_storage(state) {
            Ok(s) => s,
            Err(m) => return reject_type_error(ctx, &m),
        };
        let name = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => return reject_type_error(ctx, "caches.open requires a name"),
        };
        let cache = storage.borrow_mut().open(&name);
        let obj = make_cache_object(storage.clone(), cache, state, ctx)?;
        promise_resolve(ctx, BoaValue::from(obj))
    });
    set_method(&storage_proto, ctx, state, "has", 1, |_this, args, state, ctx| {
        let storage = match current_storage(state) {
            Ok(s) => s,
            Err(m) => return reject_type_error(ctx, &m),
        };
        let name = args.first().map(|v| v.to_string(ctx)).transpose()?
            .map(|s| s.to_std_string_lossy()).unwrap_or_default();
        let has = storage.borrow().caches.contains_key(&name);
        promise_resolve(ctx, js_bool(has))
    });
    set_method(&storage_proto, ctx, state, "delete", 1, |_this, args, state, ctx| {
        let storage = match current_storage(state) {
            Ok(s) => s,
            Err(m) => return reject_type_error(ctx, &m),
        };
        let name = args.first().map(|v| v.to_string(ctx)).transpose()?
            .map(|s| s.to_std_string_lossy()).unwrap_or_default();
        let mut s = storage.borrow_mut();
        let existed = s.caches.remove(&name).is_some();
        s.order.retain(|n| n != &name);
        drop(s);
        if existed { mark_sw_dirty(state); }
        promise_resolve(ctx, js_bool(existed))
    });
    set_method(&storage_proto, ctx, state, "keys", 0, |_this, _args, state, ctx| {
        let storage = match current_storage(state) {
            Ok(s) => s,
            Err(m) => return reject_type_error(ctx, &m),
        };
        let names: Vec<BoaValue> = storage.borrow().order.iter().map(|n| js_str(n)).collect();
        { let v = BoaValue::from(JsArray::from_iter(names, ctx)); promise_resolve(ctx, v) }
    });
    set_method(&storage_proto, ctx, state, "match", 1, |_this, args, state, ctx| {
        let storage = match current_storage(state) {
            Ok(s) => s,
            Err(m) => return reject_type_error(ctx, &m),
        };
        let query = match parse_request_arg(args.first(), state, ctx) {
            Ok(q) => q,
            Err(m) => return reject_type_error(ctx, &m),
        };
        let opts = parse_options(args.get(1), ctx);
        let cache_name = args.get(1).and_then(|v| v.as_object()).and_then(|o| {
            o.get(js_string!("cacheName"), ctx).ok()
                .filter(|v| !v.is_undefined())
                .and_then(|v| v.to_string(ctx).ok())
                .map(|s| s.to_std_string_lossy())
        });
        let caches: Vec<Rc<RefCell<CacheData>>> = {
            let s = storage.borrow();
            match &cache_name {
                Some(n) => s.caches.get(n).cloned().into_iter().collect(),
                None => s.order.iter().filter_map(|n| s.caches.get(n).cloned()).collect(),
            }
        };
        for cache in caches {
            let found = cache.borrow().entries.iter()
                .find(|e| entry_matches(e, &query, opts))
                .map(|e| e.response.clone());
            if let Some(resp) = found {
                let v = make_response_value(&resp, state, ctx)?; return promise_resolve(ctx, v);
            }
        }
        promise_resolve(ctx, BoaValue::undefined())
    });
    store_in_refs(state, "__cache_storage_proto", BoaValue::from(storage_proto.clone()), ctx);
    let storage_ctor = illegal_ctor(ctx, state, "CacheStorage", storage_proto)?;

    let global = ctx.global_object();
    global.set(js_string!("Cache"), cache_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    global.set(js_string!("CacheStorage"), storage_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // `caches` accessor: secure contexts only (spec
    // [SecureContext]); singleton per realm.
    let get = native_fn(ctx, "get caches", 0, state, |_this, _args, state, ctx| {
        if !is_secure_context(state) {
            return Ok(BoaValue::undefined());
        }
        if let Some(existing) = get_from_refs(state, "__caches_obj", ctx).filter(|v| v.as_object().is_some()) {
            return Ok(existing);
        }
        let proto = get_from_refs(state, "__cache_storage_proto", ctx)
            .and_then(|v| v.as_object())
            .ok_or_else(|| type_error("CacheStorage prototype not installed"))?;
        let obj = ObjectInitializer::with_native_data_and_proto(
            CacheStorageObjectData { _marker: Cell::new(()) },
            proto,
            ctx,
        )
        .build();
        let value = BoaValue::from(obj);
        store_in_refs(state, "__caches_obj", value.clone(), ctx);
        Ok(value)
    });
    define_accessor_full(&global, "caches", Some(get), None, true, true, ctx)?;
    let _ = promise_reject; // (kept for symmetry with reject helpers)
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(url: &str, vary: Option<&str>, req_lang: Option<&str>) -> CacheEntry {
        CacheEntry {
            request: StoredRequest {
                url: url.into(),
                method: "GET".into(),
                headers: req_lang
                    .map(|l| vec![("accept-language".into(), l.into())])
                    .unwrap_or_default(),
            },
            response: StoredResponse {
                status: 200,
                status_text: "OK".into(),
                url: url.into(),
                response_type: "basic".into(),
                redirected: false,
                headers: vary
                    .map(|v| vec![("vary".into(), v.into())])
                    .unwrap_or_default(),
                body: Some(b"x".to_vec()),
            },
        }
    }

    #[test]
    fn match_search_method_vary() {
        let e = entry("http://a/x?q=1", Some("Accept-Language"), Some("en"));
        let mut q = e.request.clone();
        assert!(entry_matches(&e, &q, MatchOptions::default()));
        q.url = "http://a/x?q=2".into();
        assert!(!entry_matches(&e, &q, MatchOptions::default()));
        assert!(entry_matches(&e, &q, MatchOptions { ignore_search: true, ..Default::default() }));
        q = e.request.clone();
        q.method = "POST".into();
        assert!(!entry_matches(&e, &q, MatchOptions::default()));
        assert!(entry_matches(&e, &q, MatchOptions { ignore_method: true, ..Default::default() }));
        q = e.request.clone();
        q.headers = vec![("accept-language".into(), "fr".into())];
        assert!(!entry_matches(&e, &q, MatchOptions::default()));
        assert!(entry_matches(&e, &q, MatchOptions { ignore_vary: true, ..Default::default() }));
    }

    #[test]
    fn quota_counts_opaque_padding() {
        let storage = Rc::new(RefCell::new(CacheStorageData::default()));
        let cache = storage.borrow_mut().open("v1");
        // 10 opaque entries x 7MB padding > 64MiB quota.
        let pairs: Vec<_> = (0..10)
            .map(|i| {
                let mut e = entry(&format!("http://a/{i}"), None, None);
                e.response.response_type = "opaque".into();
                e.response.status = 0;
                (e.request, e.response)
            })
            .collect();
        let err = batch_put(&storage, &cache, pairs).unwrap_err();
        assert!(err.0, "quota error expected: {err:?}");
        assert!(cache.borrow().entries.is_empty(), "atomic: nothing stored");
    }

    #[test]
    fn validate_put_rejections() {
        let e = entry("http://a/x", None, None);
        assert!(validate_put(&e.request, &e.response).is_ok());
        let mut r = e.request.clone();
        r.method = "POST".into();
        assert!(validate_put(&r, &e.response).is_err());
        let mut s = e.response.clone();
        s.status = 206;
        assert!(validate_put(&e.request, &s).is_err());
        let s2 = entry("http://a/x", Some("*"), None).response;
        assert!(validate_put(&e.request, &s2).is_err());
    }
}
