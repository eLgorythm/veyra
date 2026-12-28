//! `Request` — constructor, prototype, and the shared
//! construction steps (M170).
//!
//! The `Request` constructor (Fetch §4.2) and the
//! `fetch(Request)` path in `bindings.rs` both run
//! [`construct_request`]: parse the input (a string, or
//! another `Request` to copy), apply the `init` dictionary
//! field-by-field, validate method/mode/referrer/signal,
//! sanitize the headers through the guard, and extract the
//! body. `RequestData` is the record the constructor
//! produces; a `Request` object is a native object holding
//! one (like `ResponseData` in `bindings.rs`).
//!
//! Bodies are byte vectors (no streams): `clone()` copies
//! the bytes, so the source and the clone stay
//! independently consumable — the spec tees the stream;
//! byte bodies tee by copy. The `signal` is the SAME
//! `AbortSignal` object (the constructor's input signal or
//! `init.signal`, else a fresh signal) — Veyra has no
//! dependent-signal composition, so this is a D3
//! approximation, not the spec's dependent signal.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use boa_engine::object::{builtins::JsFunction, FunctionObjectBuilder, ObjectInitializer};
use boa_engine::{
    js_string, Context, JsData, JsError as BoaError, JsNativeError, JsObject, JsString,
    JsValue as BoaValue,
};
use boa_gc::{custom_trace, Finalize, Trace};

use crate::abort_bindings::AbortSignalState;
use crate::bindings::{
    called_with_new, define_accessor, define_data, get_from_refs, js_bool, js_str, make_native,
    native_fn, next_ref_id, parse_json_bytes, promise_reject, promise_resolve,
    reject_type_error, resolve_request_url, set_method, store_in_refs, try_consume_body,
    type_error,
};
use crate::headers::{
    fill_guarded, get_from_list, headers_append, make_headers_object, pairs_from_init,
    HeadersGuard,
};
use crate::runtime::{boa_error_to_js, HostState, JsError};
use veyra_core::parse_url;

/// The record a `Request` object holds. Mirrors the spec's
/// `Request` slots (Fetch §4.2): `url` is the serialized
/// URL (with fragment — `to_href()`); `referrer` is the
/// internal slot (`"client"` | `"no-referrer"` | a serialized
/// URL; the getter maps `"client"` → `"about:client"` and
/// `"no-referrer"` → `""`); `signal_state` is the signal's
/// state and `signal_ref_id` the refs key under which the
/// signal JS object is stored
/// (`"__request_signal_<id>"`); `is_reload_navigation` /
/// `is_history_navigation` are always false in Veyra (the
/// constructor clears them whenever `init` is non-empty,
/// and a fresh request has them unset). No JS references:
/// the trace impl is empty.
#[derive(Debug)]
pub(crate) struct RequestData {
    pub(crate) url: String,
    pub(crate) method: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Option<Vec<u8>>,
    pub(crate) used: Cell<bool>,
    pub(crate) body_stream: Cell<u64>,
    pub(crate) mode: String,
    pub(crate) credentials: String,
    pub(crate) cache: String,
    pub(crate) redirect: String,
    pub(crate) referrer: String,
    pub(crate) referrer_policy: String,
    pub(crate) integrity: String,
    pub(crate) keepalive: bool,
    pub(crate) destination: String,
    pub(crate) duplex: Option<String>,
    pub(crate) signal_state: Option<Rc<RefCell<AbortSignalState>>>,
    pub(crate) signal_ref_id: u64,
    pub(crate) is_reload_navigation: bool,
    pub(crate) is_history_navigation: bool,
}

impl JsData for RequestData {}
impl Finalize for RequestData {}
unsafe impl Trace for RequestData {
    // Plain Rust data — no `Gc` references to trace.
    custom_trace!(this, _mark, {});
}

/// Format a Boa error as the message a `String`-typed
/// construction failure carries (the constructor wraps it
/// with `type_error(msg)`; `fetch_binding` rejects with it).
fn boa_msg(e: BoaError) -> String {
    format!("{e}")
}

/// Normalize a method (Fetch §4.2 step 15 / "normalize a
/// method"): only the six standard methods are uppercased
/// (`DELETE`, `GET`, `HEAD`, `OPTIONS`, `POST`, `PUT`);
/// any other valid token keeps its case (Chrome: `new
/// Request('/', {method: 'X-Custom'}).method` is
/// `'X-Custom'`, not `'X-CUSTOM'`).
fn normalize_method(method: &str) -> String {
    if matches!(
        method.to_ascii_lowercase().as_str(),
        "delete" | "get" | "head" | "options" | "post" | "put"
    ) {
        method.to_ascii_uppercase()
    } else {
        method.to_string()
    }
}

/// A `Request` method is valid when it is a token and not a
/// forbidden method (Fetch §4.2 steps 14–15).
pub(crate) fn is_valid_request_method(method: &str) -> bool {
    // A token: visible ASCII except the separators
    // `()<>@,;:\"/[]?={}` and control characters.
    !method.is_empty()
        && method.bytes().all(|b| {
            (33..=126).contains(&b) && !matches!(b, b'(' | b')' | b'<' | b'>' | b'@' | b',' | b';' | b':' | b'\\' | b'"' | b'/' | b'[' | b']' | b'?' | b'=' | b'{' | b'}' | b' ')
        })
        && !crate::cors::is_forbidden_method(method)
}

/// Whether the raw input string carries userinfo
/// (Fetch §4.2 step 4: a URL that includes credentials is
/// rejected). `VeyraUrl` strips userinfo silently, so this
/// runs on the raw string: the authority is the segment
/// between `://` and the first `/`, `?` or `#`, and it
/// includes credentials when it contains `@`.
pub(crate) fn url_includes_credentials(input: &str) -> bool {
    let after_scheme = if let Some(rest) = input.split("://").nth(1) {
        rest
    } else if let Some(rest) = input.strip_prefix("//") {
        // A protocol-relative URL (`//user@host/path`)
        // resolves against the base with the same authority.
        rest
    } else {
        return false;
    };
    let authority_end = after_scheme
        .find(|c| c == '/' || c == '?' || c == '#')
        .unwrap_or(after_scheme.len());
    after_scheme[..authority_end].contains('@')
}

/// A `RequestInit` member, if present and not `undefined`
/// (WebIDL: a present-but-`undefined` member is absent).
/// `null` counts as absent — the codebase's simplified
/// WebIDL; the only member where `null` is NOT absent is
/// `headers` (the union rejects it), which the headers step
/// reads with a direct `get` instead.
fn init_member(
    init: Option<&JsObject>,
    name: &str,
    ctx: &mut Context,
) -> Result<Option<BoaValue>, String> {
    let Some(init) = init else {
        return Ok(None);
    };
    let v = init
        .get(JsString::from(name), ctx)
        .map_err(boa_msg)?;
    if v.is_undefined() || v.is_null() {
        Ok(None)
    } else {
        Ok(Some(v))
    }
}

/// Whether the `RequestInit` dictionary is empty (no member
/// present with a non-`undefined` value — Fetch §4.2 steps
/// 10–13 only run when it is non-empty).
fn init_is_empty(init: Option<&JsObject>, ctx: &mut Context) -> Result<bool, String> {
    let Some(init) = init else {
        return Ok(true);
    };
    const MEMBERS: [&str; 15] = [
        "method", "headers", "body", "referrer", "referrerPolicy", "mode", "credentials",
        "cache", "redirect", "integrity", "keepalive", "signal", "duplex", "window",
        "priority",
    ];
    for member in MEMBERS {
        if init_member(Some(init), member, ctx)?.is_some() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The `Request` constructor steps (Fetch §4.2), shared by
/// the `Request` constructor and `fetch(Request)` — the
/// latter runs them over (input Request, init) per Fetch
/// §4.1 step 1. Errors are plain strings: the constructor
/// wraps them with `type_error(msg)`, and `fetch_binding`
/// rejects with them.
///
/// Steps, in spec order:
/// 1. input: a `Request` is copied field-by-field; anything
///    else stringifies and parses against the document base
///    (failure → TypeError; a URL with credentials →
///    TypeError). The string-input fallback mode is `"cors"`.
/// 2. `init.window` present and non-null → TypeError.
/// 3. When `init` is non-empty: `mode` `navigate` becomes
///    `same-origin`, the referrer becomes `"client"`, the
///    referrer policy becomes `""`, and the reload/history
///    flags are cleared.
/// 4. `referrer`: `""` → `"no-referrer"`; `about:client` or
///    a cross-origin referrer → `"client"`; a same-origin
///    referrer URL is stored as-is (the getter exposes the
///    serialized URL).
/// 5–9. `referrerPolicy` / `mode` / `credentials` /
///    `cache` are WebIDL enums (unknown → TypeError);
///    `mode` `"navigate"` → TypeError; `cache`
///    `"only-if-cached"` with a mode other than
///    `"same-origin"` → TypeError.
/// 10–13. `redirect`, `integrity`, `keepalive` (a
///    boolean), `method` (token, not forbidden, normalized
///    to uppercase).
/// 14. `signal`: `init.signal` if present (must be an
///    `AbortSignal`), else the input's; otherwise a fresh
///    signal (D3 — the same object, not a dependent signal).
/// 15. `priority` (validated, not stored — there is no
///    `priority` getter) and `duplex` (only `"half"`).
/// 16. Headers: the guard is `request`, or
///    `request-no-cors` when the mode is no-cors, set
///    BEFORE the fill. When `init` is empty the headers
///    are copied as-is (already sanitized at the input's
///    construction); otherwise they are re-filled through
///    the guard — `init.headers`, when present, REPLACES
///    the copied headers; when absent, the copied headers
///    are re-filled (sanitized).
/// 17. Body: GET/HEAD with any body (init or input) →
///    TypeError; an init body is extracted (any extraction
///    failure → TypeError) and its default `Content-Type`
///    appended when absent (through the guard — under
///    no-cors a multipart type is silently skipped); with
///    no init body an input body is used as-is, but a USED
///    input body throws (a used input body does NOT throw
///    when `init.body` replaces it).
pub(crate) fn construct_request(
    input: &BoaValue,
    init: Option<&JsObject>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<RequestData, String> {
    // ---- input ----
    let mut url = String::new();
    let mut method = "GET".to_string();
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut input_body: Option<Vec<u8>> = None;
    let mut input_used = false;
    let mut mode = "cors".to_string();
    let mut credentials = "same-origin".to_string();
    let mut cache = "default".to_string();
    let mut redirect = "follow".to_string();
    let mut referrer = "client".to_string();
    let mut referrer_policy = String::new();
    let mut integrity = String::new();
    let mut keepalive = false;
    let mut destination = String::new();
    let mut duplex: Option<String> = None;
    let mut signal_state: Option<Rc<RefCell<AbortSignalState>>> = None;
    let mut signal_obj: Option<BoaValue> = None;

    let mut from_request = false;
    if let Some(obj) = input.as_object() {
        if let Some(data) = obj.downcast_ref::<RequestData>() {
            url = data.url.clone();
            method = data.method.clone();
            headers = data.headers.clone();
            input_body = data.body.clone();
            input_used = data.used.get();
            mode = data.mode.clone();
            credentials = data.credentials.clone();
            cache = data.cache.clone();
            redirect = data.redirect.clone();
            referrer = data.referrer.clone();
            referrer_policy = data.referrer_policy.clone();
            integrity = data.integrity.clone();
            keepalive = data.keepalive;
            destination = data.destination.clone();
            duplex = data.duplex.clone();
            signal_state = data.signal_state.clone();
            signal_obj = get_from_refs(
                state,
                &format!("__request_signal_{}", data.signal_ref_id),
                ctx,
            )
            .filter(|v| !v.is_undefined());
            from_request = true;
        }
    }
    if !from_request {
        // A string (or anything else — it stringifies, so a
        // `URL` object contributes its `href`).
        let input_str = input
            .to_string(ctx)
            .map_err(boa_msg)?
            .to_std_string_lossy();
        if url_includes_credentials(&input_str) {
            return Err(format!("Request URL '{input_str}' includes credentials"));
        }
        let parsed = resolve_request_url(&input_str, state)
            .ok_or_else(|| format!("Request: invalid URL '{input_str}'"))?;
        url = parsed.to_href();
        // The string-input fallback mode is `"cors"` — it
        // applies when `init.mode` is absent (step 19).
    }

    // ---- init.window (step 10) ----
    if init_member(init, "window", ctx)?.is_some() {
        return Err("Request window must be null".to_string());
    }

    // ---- the non-empty-init reset (steps 11–13) ----
    let init_empty = init_is_empty(init, ctx)?;
    if !init_empty {
        if mode == "navigate" {
            mode = "same-origin".to_string();
        }
        referrer = "client".to_string();
        referrer_policy = String::new();
    }

    // ---- referrer (step 16) ----
    if let Some(r) = init_member(init, "referrer", ctx)? {
        let s = r
            .to_string(ctx)
            .map_err(boa_msg)?
            .to_std_string_lossy();
        if s.is_empty() {
            referrer = "no-referrer".to_string();
        } else {
            let parsed = resolve_request_url(&s, state)
                .ok_or_else(|| format!("Request referrer '{s}' is not a valid URL"))?;
            let same_origin = match &state.borrow().shared.borrow().document_url {
                Some(doc) => parse_url(doc)
                    .map(|d| {
                        d.scheme == parsed.scheme
                            && d.host == parsed.host
                            && d.effective_port() == parsed.effective_port()
                    })
                    .unwrap_or(false),
                None => false,
            };
            if (parsed.scheme == "about" && parsed.path == "client") || !same_origin {
                referrer = "client".to_string();
            } else {
                referrer = parsed.to_href();
            }
        }
    }

    // ---- referrerPolicy / mode / credentials / cache (steps 17–20) ----
    if let Some(rp) = init_member(init, "referrerPolicy", ctx)? {
        let s = rp
            .to_string(ctx)
            .map_err(boa_msg)?
            .to_std_string_lossy();
        match s.as_str() {
            "" | "no-referrer" | "no-referrer-when-downgrade" | "same-origin"
            | "origin" | "strict-origin" | "origin-when-cross-origin"
            | "strict-origin-when-cross-origin" | "unsafe-url" => referrer_policy = s,
            _ => return Err(format!("Request referrerPolicy '{s}' is not supported")),
        }
    }
    if let Some(m) = init_member(init, "mode", ctx)? {
        let s = m
            .to_string(ctx)
            .map_err(boa_msg)?
            .to_std_string_lossy();
        match s.as_str() {
            "same-origin" | "cors" | "no-cors" | "navigate" => mode = s,
            _ => return Err(format!("Request mode '{s}' is not supported")),
        }
    }
    if mode == "navigate" {
        return Err("Request mode 'navigate' is not supported".to_string());
    }
    if let Some(c) = init_member(init, "credentials", ctx)? {
        let s = c
            .to_string(ctx)
            .map_err(boa_msg)?
            .to_std_string_lossy();
        match s.as_str() {
            "omit" | "same-origin" | "include" => credentials = s,
            _ => return Err(format!("Request credentials '{s}' is not supported")),
        }
    }
    if let Some(c) = init_member(init, "cache", ctx)? {
        let s = c
            .to_string(ctx)
            .map_err(boa_msg)?
            .to_std_string_lossy();
        match s.as_str() {
            "default" | "no-store" | "reload" | "no-cache" | "force-cache"
            | "only-if-cached" => cache = s,
            _ => return Err(format!("Request cache '{s}' is not supported")),
        }
    }
    if cache == "only-if-cached" && mode != "same-origin" {
        return Err(
            "Request cache 'only-if-cached' requires mode 'same-origin'".to_string(),
        );
    }
    if let Some(r) = init_member(init, "redirect", ctx)? {
        let s = r
            .to_string(ctx)
            .map_err(boa_msg)?
            .to_std_string_lossy();
        match s.as_str() {
            "follow" | "error" | "manual" => redirect = s,
            _ => return Err(format!("Request redirect '{s}' is not supported")),
        }
    }
    if let Some(i) = init_member(init, "integrity", ctx)? {
        integrity = i
            .to_string(ctx)
            .map_err(boa_msg)?
            .to_std_string_lossy();
    }
    if let Some(k) = init_member(init, "keepalive", ctx)? {
        keepalive = k.to_boolean();
    }
    if let Some(m) = init_member(init, "method", ctx)? {
        let s = m
            .to_string(ctx)
            .map_err(boa_msg)?
            .to_std_string_lossy();
        if !is_valid_request_method(&s) {
            return Err(format!("Request method '{s}' is not allowed"));
        }
        method = normalize_method(&s);
    }
    // `mode: "no-cors"` + a non-safelisted method →
    // TypeError (Fetch §4.2 step 20 — the mode/method
    // combination is validated once both are known).
    if mode == "no-cors" && !crate::cors::is_cors_safelisted_method(&method) {
        return Err(format!(
            "Request method '{method}' is not allowed with mode 'no-cors'"
        ));
    }

    // ---- signal (step 24) ----
    if let Some(sig) = init_member(init, "signal", ctx)? {
        let Some(st) = crate::abort_bindings::signal_state_of(&sig) else {
            return Err("Request signal is not an AbortSignal".to_string());
        };
        signal_state = Some(st);
        signal_obj = Some(sig);
    }

    // ---- priority / duplex (steps 27–28, validation only) ----
    if let Some(p) = init_member(init, "priority", ctx)? {
        let s = p
            .to_string(ctx)
            .map_err(boa_msg)?
            .to_std_string_lossy();
        if !matches!(s.as_str(), "high" | "low" | "auto") {
            return Err(format!("Request priority '{s}' is not supported"));
        }
        // Validated but not stored: no `priority` getter and
        // no internal-priority model in Veyra.
    }
    if let Some(d) = init_member(init, "duplex", ctx)? {
        let s = d
            .to_string(ctx)
            .map_err(boa_msg)?
            .to_std_string_lossy();
        match s.as_str() {
            "half" => duplex = Some("half".to_string()),
            _ => return Err(format!("Request duplex '{s}' is not supported")),
        }
    }

    // ---- headers (steps 29–31) ----
    let guard = if mode == "no-cors" {
        HeadersGuard::RequestNoCors
    } else {
        HeadersGuard::Request
    };
    let mut final_headers: Vec<(String, String)> = Vec::new();
    if init_empty {
        // Copy as-is: already sanitized at the input's
        // construction (or empty for a string input).
        final_headers = headers;
    } else {
        // `init.headers`, when present (and non-`undefined`
        // — `null` rejects in `pairs_from_init`, per the
        // union), REPLACES the copied headers; when absent,
        // the copied headers are re-filled through the guard
        // (sanitized).
        let headers_member = match init {
            Some(o) => {
                let v = o
                    .get(JsString::from("headers"), ctx)
                    .map_err(boa_msg)?;
                if v.is_undefined() {
                    None
                } else {
                    Some(v)
                }
            }
            None => None,
        };
        let fill_pairs = match headers_member {
            Some(h) => pairs_from_init(&h, ctx).map_err(boa_msg)?,
            None => headers,
        };
        fill_guarded(&mut final_headers, fill_pairs, guard)?;
    }

    // ---- body (steps 32–41) ----
    let init_body_member = init_member(init, "body", ctx)?;
    if (init_body_member.is_some() || input_body.is_some())
        && (method == "GET" || method == "HEAD")
    {
        return Err("Request with GET/HEAD method cannot have a body".to_string());
    }
    let mut final_body: Option<Vec<u8>> = None;
    if let Some(b) = init_body_member {
        let mut body_content_type: Option<String> = None;
        match crate::shared_body::extract_request_body(&b, ctx, state) {
            Ok(Some((bytes, ct))) => {
                final_body = Some(bytes);
                body_content_type = ct;
            }
            Ok(None) => {}
            Err(e) => return Err(boa_msg(e)),
        }
        // The default `Content-Type`, appended when absent —
        // through the guard, so under no-cors a multipart
        // type is silently skipped (the append steps).
        if let Some(ct) = body_content_type {
            if final_body.is_some()
                && get_from_list(&final_headers, "content-type").is_none()
            {
                headers_append(&mut final_headers, "Content-Type", &ct, guard)?;
            }
        }
    } else if let Some(bytes) = input_body {
        // No init body: the input body is used as-is, but a
        // USED input body throws (a used input body does NOT
        // throw when `init.body` replaces it — that branch
        // is above).
        if input_used {
            return Err("Request body already used".to_string());
        }
        final_body = Some(bytes);
    }

    // ---- signal object (step 24, resolved last) ----
    let (signal_obj, signal_state) = match (signal_obj, signal_state) {
        (Some(obj), Some(st)) => (obj, Some(st)),
        _ => {
            let (obj, st) = crate::abort_bindings::fresh_signal(ctx, state)
                .map_err(boa_msg)?;
            (BoaValue::from(obj), Some(st))
        }
    };
    let signal_ref_id = next_ref_id(state);
    store_in_refs(
        state,
        &format!("__request_signal_{signal_ref_id}"),
        signal_obj,
        ctx,
    );

    Ok(RequestData {
        url,
        method,
        headers: final_headers,
        body: final_body,
        used: Cell::new(false),
            body_stream: Cell::new(0),
        mode,
        credentials,
        cache,
        redirect,
        referrer,
        referrer_policy,
        integrity,
        keepalive,
        destination,
        duplex,
        signal_state,
        signal_ref_id,
        is_reload_navigation: false,
        is_history_navigation: false,
    })
}

/// The `Request` prototype: the Body mixin (`bodyUsed`
/// accessor, `text()`, `json()`, `blob()`,
/// `arrayBuffer()`), plus `clone()`. The scalar getters
/// are data properties on the object (see
/// `build_request_object`), like `Response`'s.
pub(crate) fn build_request_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    // `bodyUsed` — get-only accessor over the data's `used`
    // (Fetch §5.3, same shape as `Response.bodyUsed`).
    let get = native_fn(ctx, "get bodyUsed", 0, state, |this, _args, state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-Request object"));
        };
        let Some(data) = obj.downcast_ref::<RequestData>() else {
            return Err(type_error("method called on a non-Request object"));
        };
        let (disturbed, _) =
            crate::streams_bindings::body_stream_state(&data.body_stream, ctx, state);
        Ok(js_bool(data.used.get() || disturbed))
    });
    define_accessor(&proto, "bodyUsed", Some(get), None, ctx)?;
    // M253: `body` stream over buffered bytes (null if none).
    let get = native_fn(ctx, "get body", 0, state, |this, _args, state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-Request object"));
        };
        let Some(data) = obj.downcast_ref::<RequestData>() else {
            return Err(type_error("method called on a non-Request object"));
        };
        crate::streams_bindings::body_stream(&data.body, &data.body_stream, ctx, state)
    });
    define_accessor(&proto, "body", Some(get), None, ctx)?;
    set_method(&proto, ctx, state, "text", 0, |this, _args, state, ctx| {
        let body = match try_consume_this(this, ctx, state)? {
            Ok(body) => body,
            Err(msg) => return reject_type_error(ctx, &msg),
        };
        let text = String::from_utf8_lossy(&body).into_owned();
        promise_resolve(ctx, js_str(&text))
    });
    set_method(&proto, ctx, state, "json", 0, |this, _args, state, ctx| {
        // Consume FIRST (same order as `Response.json()`):
        // invalid JSON rejects with the `SyntaxError` from
        // `JSON.parse` AND leaves `bodyUsed` true.
        let body = match try_consume_this(this, ctx, state)? {
            Ok(body) => body,
            Err(msg) => return reject_type_error(ctx, &msg),
        };
        match parse_json_bytes(ctx, &body) {
            Ok(value) => promise_resolve(ctx, value),
            Err(err) => {
                let reason = err.into_opaque(ctx)?;
                promise_reject(ctx, reason)
            }
        }
    });
    // `Request.blob()` (Fetch §5.3) — consume, then a `Blob`
    // of the bytes whose type is the request's
    // `Content-Type`. A null body resolves an empty Blob
    // with type `""`.
    set_method(&proto, ctx, state, "blob", 0, |this, _args, state, ctx| {
        let (body, type_) = {
            let Some(obj) = this.as_object() else {
                return Err(type_error("method called on a non-Request object"));
            };
            let Some(data) = obj.downcast_ref::<RequestData>() else {
                return Err(type_error("method called on a non-Request object"));
            };
            let type_ = get_from_list(&data.headers, "content-type")
                .map(|v| crate::blob_bindings::sanitize_blob_type(&v))
                .unwrap_or_default();
            let (disturbed, locked) =
                crate::streams_bindings::body_stream_state(&data.body_stream, ctx, state);
            let body = match if disturbed || locked {
                Err("Request body already used".to_string())
            } else {
                try_consume_body(&data.body, &data.used, "Request")
            } {
                Ok(body) => body,
                Err(msg) => return reject_type_error(ctx, &msg),
            };
            (body, type_)
        };
        let blob = crate::blob_bindings::make_blob_object(
            std::rc::Rc::new(body),
            type_,
            ctx,
            state,
        )?;
        promise_resolve(ctx, BoaValue::from(blob))
    });
    // `Request.arrayBuffer()` (Fetch §5.3) — consume, then
    // an `ArrayBuffer` copy of the bytes.
    set_method(
        &proto,
        ctx,
        state,
        "arrayBuffer",
        0,
        |this, _args, state, ctx| {
            let body = match try_consume_this(this, ctx, state)? {
                Ok(body) => body,
                Err(msg) => return reject_type_error(ctx, &msg),
            };
            let buffer = crate::blob_bindings::make_array_buffer(&body, ctx)?;
            promise_resolve(ctx, buffer)
        },
    );
    // `Request.clone()` (Fetch §4.2 + §2.2.6 "clone a
    // request") — a copy of every field with a fresh `used`
    // flag and a fresh signal refs id holding the SAME
    // signal object (D3: the spec clones to a dependent
    // signal; Veyra shares the object). Throws `TypeError`
    // synchronously when the body is already used.
    set_method(&proto, ctx, state, "clone", 0, |this, _args, state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-Request object"));
        };
        let Some(data) = obj.downcast_ref::<RequestData>() else {
            return Err(type_error("method called on a non-Request object"));
        };
        let (disturbed, locked) =
            crate::streams_bindings::body_stream_state(&data.body_stream, ctx, state);
        if data.used.get() || disturbed || locked {
            return Err(type_error("Request body already used"));
        }
        let signal_obj = get_from_refs(
            state,
            &format!("__request_signal_{}", data.signal_ref_id),
            ctx,
        )
        .filter(|v| !v.is_undefined());
        let signal_ref_id = next_ref_id(state);
        if let Some(obj) = &signal_obj {
            store_in_refs(
                state,
                &format!("__request_signal_{signal_ref_id}"),
                obj.clone(),
                ctx,
            );
        }
        let clone_data = RequestData {
            url: data.url.clone(),
            method: data.method.clone(),
            headers: data.headers.clone(),
            body: data.body.clone(),
            used: Cell::new(false),
            body_stream: Cell::new(0),
            mode: data.mode.clone(),
            credentials: data.credentials.clone(),
            cache: data.cache.clone(),
            redirect: data.redirect.clone(),
            referrer: data.referrer.clone(),
            referrer_policy: data.referrer_policy.clone(),
            integrity: data.integrity.clone(),
            keepalive: data.keepalive,
            destination: data.destination.clone(),
            duplex: data.duplex.clone(),
            signal_state: data.signal_state.clone(),
            signal_ref_id,
            is_reload_navigation: data.is_reload_navigation,
            is_history_navigation: data.is_history_navigation,
        };
        let clone_obj = build_request_object(clone_data, ctx, state)?;
        Ok(BoaValue::from(clone_obj))
    });
    Ok(proto)
}

/// Consume `this`'s body (the Body-mixin shared step for
/// `Request`): downcast, then `try_consume_body`. The
/// outer `Result` is a non-Request `this`; the inner
/// `Result` is the consume outcome (a used body is a
/// `TypeError` message, rejected by the caller).
fn try_consume_this(
    this: &BoaValue,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<Result<Vec<u8>, String>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-Request object"));
    };
    let Some(data) = obj.downcast_ref::<RequestData>() else {
        return Err(type_error("method called on a non-Request object"));
    };
    let (disturbed, locked) =
        crate::streams_bindings::body_stream_state(&data.body_stream, ctx, state);
    if disturbed || locked {
        return Ok(Err("Request body already used".to_string()));
    }
    Ok(try_consume_body(&data.body, &data.used, "Request"))
}

/// Build a `Request` object from a record: the scalar
/// getters are data properties (like `Response`'s), and
/// `headers` holds the [SameObject] `Headers` object
/// built from the record's list with its guard. The
/// `signal` data property holds the signal JS object from
/// the refs (stored under
/// `"__request_signal_<signal_ref_id>"` at construction);
/// a missing entry yields `undefined` (unreachable by
/// construction — every `RequestData` stores one).
pub(crate) fn build_request_object(
    data: RequestData,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__request_proto", ctx).and_then(|v| v.as_object())
    {
        Some(proto) => proto,
        None => return Err(type_error("Request prototype not installed")),
    };
    let guard = if data.mode == "no-cors" {
        HeadersGuard::RequestNoCors
    } else {
        HeadersGuard::Request
    };
    let headers_obj = make_headers_object(data.headers.clone(), guard, ctx, state)?;
    let signal_obj = get_from_refs(
        state,
        &format!("__request_signal_{}", data.signal_ref_id),
        ctx,
    )
    .unwrap_or_default();
    // The `referrer` getter: `"client"` → `"about:client"`,
    // `"no-referrer"` → `""`, a stored URL as-is.
    let referrer_attr = match data.referrer.as_str() {
        "client" => "about:client".to_string(),
        "no-referrer" => String::new(),
        other => other.to_string(),
    };
    let method = data.method.clone();
    let url = data.url.clone();
    let mode = data.mode.clone();
    let credentials = data.credentials.clone();
    let cache = data.cache.clone();
    let redirect = data.redirect.clone();
    let referrer_policy = data.referrer_policy.clone();
    let integrity = data.integrity.clone();
    let keepalive = data.keepalive;
    let destination = data.destination.clone();
    let duplex = data.duplex.clone();
    let is_reload = data.is_reload_navigation;
    let is_history = data.is_history_navigation;
    let obj = ObjectInitializer::with_native_data_and_proto(data, proto, ctx).build();
    define_data(&obj, "method", js_str(&method), true, true, true, ctx)
        .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(&obj, "url", js_str(&url), true, true, true, ctx)
        .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(
        &obj,
        "headers",
        BoaValue::from(headers_obj),
        true,
        true,
        true,
        ctx,
    )
    .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(&obj, "destination", js_str(&destination), true, true, true, ctx)
        .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(&obj, "referrer", js_str(&referrer_attr), true, true, true, ctx)
        .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(
        &obj,
        "referrerPolicy",
        js_str(&referrer_policy),
        true,
        true,
        true,
        ctx,
    )
    .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(&obj, "mode", js_str(&mode), true, true, true, ctx)
        .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(
        &obj,
        "credentials",
        js_str(&credentials),
        true,
        true,
        true,
        ctx,
    )
    .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(&obj, "cache", js_str(&cache), true, true, true, ctx)
        .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(&obj, "redirect", js_str(&redirect), true, true, true, ctx)
        .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(&obj, "integrity", js_str(&integrity), true, true, true, ctx)
        .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(&obj, "keepalive", js_bool(keepalive), true, true, true, ctx)
        .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(
        &obj,
        "isReloadNavigation",
        js_bool(is_reload),
        true,
        true,
        true,
        ctx,
    )
    .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(
        &obj,
        "isHistoryNavigation",
        js_bool(is_history),
        true,
        true,
        true,
        ctx,
    )
    .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(&obj, "signal", signal_obj, true, true, true, ctx)
        .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    let duplex_value = match &duplex {
        Some(d) => js_str(d),
        None => BoaValue::undefined(),
    };
    define_data(&obj, "duplex", duplex_value, true, true, true, ctx)
        .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    Ok(obj)
}

/// The `Request` constructor (Fetch §4.2): `new
/// Request(input, init?)`, length 1. The prototype is
/// looked up from the refs at call time (the M169 rule —
/// never capture a `JsObject` in a `make_native` closure).
/// A plain call (`Request(...)` without `new`) throws
/// `TypeError` — checked with `called_with_new`, since
/// Boa's `constructor(true)` flag does not enforce it for
/// native functions.
fn build_request_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, |this, args, state, ctx| {
        if !called_with_new(this, ctx) {
            return Err(type_error(
                "Request constructor cannot be called without 'new'",
            ));
        }
        let Some(input) = args.first() else {
            return Err(type_error("Request constructor requires an argument"));
        };
        let init_obj = args.get(1).and_then(|v| v.as_object());
        let data =
            construct_request(input, init_obj.as_ref(), ctx, state).map_err(type_error)?;
        let obj = build_request_object(data, ctx, state)?;
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("Request")
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let proto = match get_from_refs(state, "__request_proto", ctx)
            .and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => {
                return Err(boa_error_to_js(
                    &type_error("Request prototype not installed"),
                    None,
                ))
            }
        };
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    Ok(ctor)
}

/// Install the `Request` global. Called from
/// `install_globals` after `install_headers` (the proto is
/// built there, next to the response proto).
pub(crate) fn install_request(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let ctor = build_request_constructor(ctx, state)?;
    ctx.global_object()
        .set(js_string!("Request"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}


#[cfg(test)]
mod request_tests {
    use super::*;

    #[test]
    fn method_validation() {
        // Valid tokens, incl. lowercase (normalized later).
        assert!(is_valid_request_method("GET"));
        assert!(is_valid_request_method("get"));
        assert!(is_valid_request_method("X-Custom-Method"));
        // Forbidden methods (Fetch §2.2.1).
        assert!(!is_valid_request_method("CONNECT"));
        assert!(!is_valid_request_method("TRACE"));
        assert!(!is_valid_request_method("TRACK"));
        assert!(!is_valid_request_method("trace"));
        // Not tokens.
        assert!(!is_valid_request_method(""));
        assert!(!is_valid_request_method("Bad Method"));
        assert!(!is_valid_request_method("GET/POST"));
        assert!(!is_valid_request_method("GET\n"));
    }

    #[test]
    fn method_normalization() {
        // Only the six standard methods are uppercased.
        assert_eq!(normalize_method("get"), "GET");
        assert_eq!(normalize_method("Post"), "POST");
        assert_eq!(normalize_method("DELETE"), "DELETE");
        assert_eq!(normalize_method("options"), "OPTIONS");
        // Any other valid token keeps its case.
        assert_eq!(normalize_method("X-Custom"), "X-Custom");
        assert_eq!(normalize_method("x-foo-bar"), "x-foo-bar");
    }

    #[test]
    fn credentials_in_raw_url() {
        assert!(url_includes_credentials("http://user@example.com/"));
        assert!(url_includes_credentials(
            "http://user:pass@example.com:8080/path"
        ));
        assert!(url_includes_credentials("//user@example.com/path"));
        assert!(!url_includes_credentials("http://example.com/"));
        assert!(!url_includes_credentials("http://example.com/p@x"));
        assert!(!url_includes_credentials("/relative/path"));
        assert!(!url_includes_credentials("https://example.com/?q=a@b"));
    }
}
