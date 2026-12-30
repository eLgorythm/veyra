//! M268 small-fix globals: `cookieStore` (Cookie Store API
//! Tier 1 over the context cookie jar hook) and
//! `CompressionStream` / `DecompressionStream` (gzip /
//! deflate / deflate-raw via flate2, buffered transform).
//!
//! Honest tiers: cookieStore reads/writes go through the
//! same `document_cookie_hook` as `document.cookie`, so only
//! name/value round-trip is authoritative; domain/path/
//! expires/sameSite report the defaults and `change` events
//! are not fired. Compression buffers all chunks and emits
//! one chunk at flush (chunking cosmetic, like Response.body
//! streams); output bytes are real zlib/gzip.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::rc::Rc;

use boa_engine::object::builtins::JsArray;
use boa_engine::object::FunctionObjectBuilder;
use boa_engine::{js_string, Context, JsError as BoaError, JsObject, JsValue as BoaValue};

use crate::bindings::{
    arg_string, define_data, get_from_refs, js_bool, js_str, make_native, native_fn,
    promise_resolve, set_method, store_in_refs, type_error,
};
use crate::blob_bindings::{array_buffer_bytes, make_array_buffer, typed_array_bytes};
use crate::runtime::{HostState, JsError};

fn cookie_pairs(state: &Rc<RefCell<HostState>>) -> Vec<(String, String)> {
    let (hook, url) = {
        let shared = state.borrow().shared.clone();
        let sh = shared.borrow();
        (sh.document_cookie_hook.clone(), sh.document_url.clone().unwrap_or_default())
    };
    let Some(hook) = hook else { return Vec::new() };
    let raw = hook(&url, None);
    raw.split(';')
        .filter_map(|part| {
            let part = part.trim();
            let (name, value) = part.split_once('=')?;
            Some((name.trim().to_string(), value.trim().to_string()))
        })
        .filter(|(name, _)| !name.is_empty())
        .collect()
}

fn cookie_write(state: &Rc<RefCell<HostState>>, value: &str) {
    let (hook, url) = {
        let shared = state.borrow().shared.clone();
        let sh = shared.borrow();
        (sh.document_cookie_hook.clone(), sh.document_url.clone().unwrap_or_default())
    };
    if let Some(hook) = hook {
        hook(&url, Some(value));
    }
}

fn cookie_object(ctx: &mut Context, name: &str, value: &str) -> BoaValue {
    let obj = JsObject::with_null_proto();
    let _ = obj.set(js_string!("name"), js_str(name), false, ctx);
    let _ = obj.set(js_string!("value"), js_str(value), false, ctx);
    let _ = obj.set(js_string!("domain"), BoaValue::null(), false, ctx);
    let _ = obj.set(js_string!("path"), js_str("/"), false, ctx);
    let _ = obj.set(js_string!("expires"), BoaValue::null(), false, ctx);
    let _ = obj.set(js_string!("secure"), js_bool(false), false, ctx);
    let _ = obj.set(js_string!("sameSite"), js_str("lax"), false, ctx);
    let _ = obj.set(js_string!("partitioned"), js_bool(false), false, ctx);
    BoaValue::from(obj)
}

fn name_arg(args: &[BoaValue], ctx: &mut Context) -> Result<Option<String>, BoaError> {
    match args.first() {
        None => Ok(None),
        Some(v) if v.is_string() => Ok(Some(v.to_string(ctx)?.to_std_string_lossy())),
        Some(v) => match v.as_object() {
            Some(obj) => match obj.get(js_string!("name"), ctx)? {
                n if n.is_string() => Ok(Some(n.to_string(ctx)?.to_std_string_lossy())),
                _ => Ok(None),
            },
            None => Ok(None),
        },
    }
}

fn install_cookie_store(ctx: &mut Context, state: &Rc<RefCell<HostState>>) -> Result<(), JsError> {
    let proto = JsObject::with_null_proto();
    set_method(&proto, ctx, state, "get", 1, |_this, args, state, ctx| {
        let name = name_arg(args, ctx)?;
        let pairs = cookie_pairs(state);
        let found = pairs.iter().find(|(n, _)| name.as_deref().is_none_or(|want| want == n));
        match found {
            Some((n, v)) => { let o = cookie_object(ctx, n, v); promise_resolve(ctx, o) }
            None => promise_resolve(ctx, BoaValue::null()),
        }
    });
    set_method(&proto, ctx, state, "getAll", 0, |_this, args, state, ctx| {
        let name = name_arg(args, ctx)?;
        let out: Vec<BoaValue> = cookie_pairs(state)
            .iter()
            .filter(|(n, _)| name.as_deref().is_none_or(|want| want == n))
            .map(|(n, v)| cookie_object(ctx, n, v))
            .collect();
        let arr = BoaValue::from(JsArray::from_iter(out, ctx));
        promise_resolve(ctx, arr)
    });
    set_method(&proto, ctx, state, "set", 1, |_this, args, state, ctx| {
        let (name, value, mut attrs) = if args.first().is_some_and(|v| v.is_string()) {
            (
                arg_string(args, 0, ctx)?,
                arg_string(args, 1, ctx).unwrap_or_default(),
                String::new(),
            )
        } else if let Some(obj) = args.first().and_then(|v| v.as_object()) {
            let get = |k: &str, ctx: &mut Context| -> String {
                obj.get(js_string!(k), ctx)
                    .ok()
                    .filter(|v| v.is_string())
                    .and_then(|v| v.to_string(ctx).ok())
                    .map(|s| s.to_std_string_lossy())
                    .unwrap_or_default()
            };
            let mut attrs = String::new();
            let path = get("path", ctx);
            if !path.is_empty() {
                attrs.push_str(&format!("; Path={path}"));
            }
            let domain = get("domain", ctx);
            if !domain.is_empty() {
                attrs.push_str(&format!("; Domain={domain}"));
            }
            let same = get("sameSite", ctx);
            if !same.is_empty() {
                attrs.push_str(&format!("; SameSite={same}"));
            }
            if obj.get(js_string!("secure"), ctx).map(|v| v.to_boolean()).unwrap_or(false) {
                attrs.push_str("; Secure");
            }
            if let Ok(exp) = obj.get(js_string!("expires"), ctx) {
                if let Some(ms) = exp.as_number() {
                    // Cookie jar hook takes Max-Age; convert.
                    let secs = ((ms / 1000.0) as i64)
                        .saturating_sub(chrono_now_secs());
                    attrs.push_str(&format!("; Max-Age={}", secs.max(0)));
                }
            }
            (get("name", ctx), get("value", ctx), attrs)
        } else {
            return Err(type_error("cookieStore.set requires name/value or options"));
        };
        if attrs.is_empty() {
            attrs = "; Path=/".to_string();
        }
        cookie_write(state, &format!("{name}={value}{attrs}"));
        promise_resolve(ctx, BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "delete", 1, |_this, args, state, ctx| {
        if let Some(name) = name_arg(args, ctx)? {
            cookie_write(state, &format!("{name}=; Path=/; Max-Age=0"));
        }
        promise_resolve(ctx, BoaValue::undefined())
    });
    let store = JsObject::from_proto_and_data(Some(proto), ());
    let global = ctx.global_object();
    define_data(&global, "cookieStore", BoaValue::from(store), true, false, true, ctx)?;
    Ok(())
}

fn chrono_now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn compress(format: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    match format {
        "gzip" => {
            let mut enc = flate2::write::GzEncoder::new(&mut out, flate2::Compression::default());
            enc.write_all(bytes).map_err(|e| e.to_string())?;
            enc.finish().map_err(|e| e.to_string())?;
        }
        "deflate" => {
            let mut enc = flate2::write::ZlibEncoder::new(&mut out, flate2::Compression::default());
            enc.write_all(bytes).map_err(|e| e.to_string())?;
            enc.finish().map_err(|e| e.to_string())?;
        }
        "deflate-raw" => {
            let mut enc = flate2::write::DeflateEncoder::new(&mut out, flate2::Compression::default());
            enc.write_all(bytes).map_err(|e| e.to_string())?;
            enc.finish().map_err(|e| e.to_string())?;
        }
        _ => return Err(format!("unsupported format {format}")),
    }
    Ok(out)
}

fn decompress(format: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    match format {
        "gzip" => flate2::read::GzDecoder::new(bytes)
            .read_to_end(&mut out)
            .map_err(|e| e.to_string())?,
        "deflate" => flate2::read::ZlibDecoder::new(bytes)
            .read_to_end(&mut out)
            .map_err(|e| e.to_string())?,
        "deflate-raw" => flate2::read::DeflateDecoder::new(bytes)
            .read_to_end(&mut out)
            .map_err(|e| e.to_string())?,
        _ => return Err(format!("unsupported format {format}")),
    };
    Ok(out)
}

fn uint8_array(ctx: &mut Context, bytes: &[u8]) -> Result<BoaValue, BoaError> {
    let buffer = make_array_buffer(bytes, ctx)?;
    let global = ctx.global_object();
    let ctor = global
        .get(js_string!("Uint8Array"), ctx)?
        .as_object()
        .ok_or_else(|| type_error("Uint8Array missing"))?;
    let ctor = boa_engine::object::builtins::JsFunction::from_object(ctor)
        .ok_or_else(|| type_error("Uint8Array missing"))?;
    Ok(BoaValue::from(ctor.construct(&[buffer], None, ctx)?))
}

fn install_compression(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &'static str,
    decompressing: bool,
) -> Result<(), JsError> {
    let proto = JsObject::with_null_proto();
    for side in ["readable", "writable"] {
        let key = format!("__{side}");
        let get = native_fn(ctx, &format!("get {side}"), 0, state, move |this, _args, _state, ctx| {
            let Some(obj) = this.as_object() else {
                return Err(type_error("getter on non-object"));
            };
            obj.get(js_string!(key.as_str()), ctx)
        });
        crate::bindings::define_accessor(&proto, side, Some(get), None, ctx)?;
    }
    // Proto via refs, NOT captured in the native closure:
    // a captured JsObject forms an untraced cycle
    // ctor -> closure -> proto -> getter -> HostState ->
    // document root, leaking the realm (m47_phase4).
    let refs_key = if decompressing {
        "__decompression_stream_proto"
    } else {
        "__compression_stream_proto"
    };
    store_in_refs(state, refs_key, BoaValue::from(proto.clone()), ctx);
    let native = make_native(state, move |this, args, state, ctx| {
        let format = arg_string(args, 0, ctx).unwrap_or_default();
        if !matches!(format.as_str(), "gzip" | "deflate" | "deflate-raw") {
            return Err(type_error(format!(
                "The provided format '{format}' is not a valid CompressionFormat"
            )));
        }
        // Buffered transform over the JS TransformStream.
        crate::streams_bindings::ensure_streams(ctx, state)?;
        let buffer: Rc<RefCell<Vec<u8>>> = Rc::new(RefCell::new(Vec::new()));
        let transformer = JsObject::with_null_proto();
        let buf = buffer.clone();
        let transform = native_fn(ctx, "transform", 2, state, move |_this, args, _state, ctx| {
            let chunk = args.first().cloned().unwrap_or(BoaValue::undefined());
            let bytes = typed_array_bytes(&chunk, ctx)
                .or_else(|| array_buffer_bytes(&chunk))
                .ok_or_else(|| type_error("chunk must be a BufferSource"))?;
            buf.borrow_mut().extend_from_slice(&bytes);
            Ok(BoaValue::undefined())
        });
        transformer.set(js_string!("transform"), transform, false, ctx)?;
        let buf = buffer.clone();
        let fmt = format.clone();
        let flush = native_fn(ctx, "flush", 1, state, move |_this, args, _state, ctx| {
            let bytes = buf.borrow().clone();
            let out = if decompressing {
                decompress(&fmt, &bytes)
            } else {
                compress(&fmt, &bytes)
            }
            .map_err(|e| type_error(format!("compression failed: {e}")))?;
            let chunk = uint8_array(ctx, &out)?;
            if let Some(controller) = args.first().and_then(|v| v.as_object()) {
                if let Ok(enqueue) = controller.get(js_string!("enqueue"), ctx) {
                    if let Some(func) = enqueue.as_callable() {
                        func.call(&BoaValue::from(controller), &[chunk], ctx)?;
                    }
                }
            }
            Ok(BoaValue::undefined())
        });
        transformer.set(js_string!("flush"), flush, false, ctx)?;
        let global = ctx.global_object();
        let ts_ctor = global
            .get(js_string!("TransformStream"), ctx)?
            .as_object()
            .and_then(boa_engine::object::builtins::JsFunction::from_object)
            .ok_or_else(|| type_error("TransformStream missing"))?;
        let ts = ts_ctor.construct(&[BoaValue::from(transformer)], None, ctx)?;
        let ts_obj = ts;
        let readable = ts_obj.get(js_string!("readable"), ctx)?;
        let writable = ts_obj.get(js_string!("writable"), ctx)?;
        let Some(this_obj) = this.as_object() else {
            return Err(type_error("constructor requires new"));
        };
        // Reparent onto our proto (readable/writable getters).
        let proto = get_from_refs(state, refs_key, ctx).and_then(|v| v.as_object());
        let _ = this_obj.set_prototype(proto);
        let _ = define_data(&this_obj, "__readable", readable, true, false, true, ctx);
        let _ = define_data(&this_obj, "__writable", writable, true, false, true, ctx);
        Ok(BoaValue::from(this_obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name(name)
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto, false, ctx);
    }
    let global = ctx.global_object();
    define_data(&global, name, BoaValue::from(ctor), true, false, true, ctx)?;
    Ok(())
}

pub(crate) fn install_m268(ctx: &mut Context, state: &Rc<RefCell<HostState>>) -> Result<(), JsError> {
    install_cookie_store(ctx, state)?;
    install_compression(ctx, state, "CompressionStream", false)?;
    install_compression(ctx, state, "DecompressionStream", true)?;
    Ok(())
}
