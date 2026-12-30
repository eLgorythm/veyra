//! Streams Tier 1 (M253, audit M247 queue #4): Readable/
//! Writable/Transform + TextEncoder/DecoderStream + queuing
//! strategies, `[Exposed=*]` (window AND worker).
//!
//! Design: the state machines are JS (promise/callback heavy),
//! but installed LAZILY — each global starts as a configurable
//! accessor whose first get evaluates the factory once per
//! realm and replaces every name with a plain data property.
//! Realm install (known-fast <50 ms pin, M244) therefore pays
//! only 12 tiny getters; a realm that never touches streams
//! never parses the factory. `Blob.stream()` / `Response.body`
//! trigger the same install from Rust via `ensure_streams`.
//!
//! Honest labels: `Response.body`/`Request.body` are streams
//! over already-buffered bytes (chunking cosmetic — no socket
//! streaming, net-stack Tier 2). BYOB (`mode:"byob"`, byte
//! sources), CompressionStream and transferable streams are
//! absent/explicitly rejected, never stubbed. A ReadableStream
//! request/response body is rejected explicitly (no upload
//! streaming; `duplex` not claimed).

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::builtins::JsFunction;
use boa_engine::{js_string, Context, JsError as BoaError, JsObject, JsValue as BoaValue};

use crate::bindings::{
    define_accessor_full, get_from_refs, native_fn_id, store_in_refs, type_error,
};
use crate::runtime::{HostState, JsError};

pub(crate) const STREAM_GLOBALS: &[&str] = &[
    "ReadableStream",
    "WritableStream",
    "TransformStream",
    "TextEncoderStream",
    "TextDecoderStream",
    "CountQueuingStrategy",
    "ByteLengthQueuingStrategy",
    "ReadableStreamDefaultReader",
    "WritableStreamDefaultWriter",
    "ReadableStreamDefaultController",
    "WritableStreamDefaultController",
    "TransformStreamDefaultController",
];

/// Install the lazy accessors. Called from window + worker
/// install, after TextEncoder/TextDecoder (the factory uses
/// them for the text streams).
pub(crate) fn install_streams_lazy(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let global = ctx.global_object();
    for (i, name) in STREAM_GLOBALS.iter().enumerate() {
        let get = native_fn_id(ctx, &format!("get {name}"), 0, state, i as u64, |_this, _args, state, id, ctx| {
            ensure_streams(ctx, state)?;
            let global = ctx.global_object();
            Ok(global.get(js_string!(STREAM_GLOBALS[id as usize]), ctx)?)
        });
        define_accessor_full(&global, name, Some(get), None, false, true, ctx)?;
    }
    Ok(())
}

/// Evaluate the factory once per realm; returns the internal
/// helper object (also cached in refs, never on the global).
pub(crate) fn ensure_streams(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    if let Some(obj) = get_from_refs(state, "__streams_internal", ctx).and_then(|v| v.as_object())
    {
        return Ok(obj);
    }
    let value = ctx.eval(boa_engine::Source::from_bytes(STREAMS_JS))?;
    let obj = value
        .as_object()
        .ok_or_else(|| type_error("streams factory failed"))?;
    store_in_refs(state, "__streams_internal", BoaValue::from(obj.clone()), ctx);
    Ok(obj)
}

fn internal_call(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &str,
    args: &[BoaValue],
) -> Result<BoaValue, BoaError> {
    let internal = ensure_streams(ctx, state)?;
    let func = internal
        .get(js_string!(name), ctx)?
        .as_object()
        .and_then(JsFunction::from_object)
        .ok_or_else(|| type_error("streams internal missing"))?;
    func.call(&BoaValue::undefined(), args, ctx)
}

/// A ReadableStream over buffered bytes (64 KiB chunks).
/// `Blob.stream()` and the Fetch body accessors share this;
/// the buffered label lives in the module docs + evaluation.
pub(crate) fn make_bytes_stream(
    bytes: &[u8],
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<BoaValue, BoaError> {
    let buffer = crate::blob_bindings::make_array_buffer(bytes, ctx)?;
    internal_call(ctx, state, "makeBytesStream", &[buffer])
}

/// Brand check without forcing install when streams were
/// never touched (a stream body implies they were).
pub(crate) fn is_readable_stream(
    value: &BoaValue,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> bool {
    if get_from_refs(state, "__streams_internal", ctx).is_none() {
        return false;
    }
    internal_call(ctx, state, "isReadableStream", std::slice::from_ref(value))
        .map(|v| v.as_boolean().unwrap_or(false))
        .unwrap_or(false)
}

/// Fetch body accessor shared by Response/Request: null body
/// → null; otherwise the SAME stream object every get (cached
/// in refs under `body_stream` id, 0 = not created yet).
pub(crate) fn body_stream(
    body: &Option<Vec<u8>>,
    body_stream: &Cell<u64>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<BoaValue, BoaError> {
    let Some(bytes) = body else {
        return Ok(BoaValue::null());
    };
    let id = body_stream.get();
    if id != 0 {
        if let Some(v) = get_from_refs(state, &format!("__body_stream_{id}"), ctx) {
            return Ok(v);
        }
    }
    let stream = make_bytes_stream(bytes, ctx, state)?;
    let id = crate::bindings::next_ref_id(state);
    store_in_refs(state, &format!("__body_stream_{id}"), stream.clone(), ctx);
    body_stream.set(id);
    Ok(stream)
}

/// Is the cached body stream disturbed or locked? (Fetch
/// "unusable" / bodyUsed.) No stream created → both false.
pub(crate) fn body_stream_state(
    body_stream: &Cell<u64>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> (bool, bool) {
    let id = body_stream.get();
    if id == 0 {
        return (false, false);
    }
    let Some(stream) = get_from_refs(state, &format!("__body_stream_{id}"), ctx) else {
        return (false, false);
    };
    let disturbed = internal_call(ctx, state, "isDisturbed", std::slice::from_ref(&stream))
        .map(|v| v.as_boolean().unwrap_or(false))
        .unwrap_or(false);
    let locked = stream
        .as_object()
        .and_then(|o| o.get(js_string!("locked"), ctx).ok())
        .and_then(|v| v.as_boolean())
        .unwrap_or(false);
    (disturbed, locked)
}

const STREAMS_JS: &str = include_str!("streams.js");

#[cfg(test)]
mod tests {
    use super::STREAM_GLOBALS;

    #[test]
    fn stream_globals_unique_and_complete() {
        let mut names: Vec<&str> = STREAM_GLOBALS.to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), STREAM_GLOBALS.len());
        for required in [
            "ReadableStream",
            "WritableStream",
            "TransformStream",
            "TextEncoderStream",
            "TextDecoderStream",
        ] {
            assert!(STREAM_GLOBALS.contains(&required), "{required}");
        }
        // Honest absence: no BYOB constructor (compression
        // landed M268 as its own global, not a stream global).
        assert!(!STREAM_GLOBALS.contains(&"CompressionStream"));
        assert!(!STREAM_GLOBALS.contains(&"ReadableStreamBYOBReader"));
    }
}
