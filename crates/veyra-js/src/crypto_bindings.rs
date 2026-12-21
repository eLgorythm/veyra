//! `crypto.getRandomValues` / `crypto.randomUUID` (Tier 1) +
//! `crypto.subtle.digest` (Tier 2) — M84.
//!
//! Design (plan §1): one module, own `install_crypto`, called
//! from `install_globals` after `file_reader` and before
//! `xhr`. RNG is `getrandom::fill` (OS CSPRNG) — never
//! hand-rolled, never `Math.random`; a `getrandom` error throws
//! a named `OperationError`, never falls back to a PRNG.
//!
//! The TypedArray WRITE path (§0.1, scratch-verified in
//! `tests/scratch_fill.rs` before this binding was written):
//! `JsArrayBuffer::data()` is immutable and `bytes_mut` is
//! `pub(crate)` in Boa, so the fill builds a source view OF
//! THE SAME KIND over a fresh `ArrayBuffer` (per-kind
//! `from_array_buffer`, which uses the INTRINSIC constructor —
//! immune to page JS overwriting the global) and calls
//! `target.set_values(view, Some(0))`. `JsTypedArray::
//! constructor` was tried first in the scratch test and
//! PROVEN WRONG: it returns the abstract `%TypedArray%`
//! constructor, which throws when called. A `Uint8Array`
//! source into a `Uint16Array` target would zero-extend each
//! byte into an element — same-kind is what makes the copy
//! reproduce the raw bytes (including `BigInt64Array` /
//! `BigUint64Array`, whose elements are read as BigInts from
//! the same bytes).
//!
//! `[SecureContext]` (§0.2): gated PER ACCESS from the live
//! per-tab `HostState::document_url` — `subtle` and
//! `randomUUID` are getters returning `undefined` outside a
//! secure context; `getRandomValues` is not gated. `crypto`
//! itself is always installed (fixed surface). No statics, no
//! `OnceLock` (M41/M42 isolation); the subtle object and the
//! `randomUUID` function are stored in `__veyra_refs` so the
//! getters are same-object.
//!
//! Errors: named `Error` objects with an own `name` (M83
//! abort-reason precedent, thrown via `BoaError::
//! from_opaque`); DOMException-named throws are real
//! `DOMException` instances since M175 (the old
//! `` `${e.name}: ${e.message}` `` gate shape still holds —
//! `name` is now the real name, `message` the bare text).

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::builtins::typed_array::TypedArrayKind;
use boa_engine::job::GenericJob;
use boa_engine::object::builtins::{
    AlignedVec, JsArrayBuffer, JsBigInt64Array, JsBigUint64Array, JsFunction, JsInt16Array,
    JsInt32Array, JsInt8Array, JsTypedArray, JsUint16Array, JsUint32Array, JsUint8Array,
    JsUint8ClampedArray,
};
use boa_engine::{js_string, Context, JsError as BoaError, JsObject, JsValue as BoaValue};
use sha1::{Digest as Sha1Digest, Sha1};
use sha2::{Sha256, Sha384, Sha512};

use crate::bindings::{
    construct_dom_exception, define_accessor, deferred_promise, get_from_refs,
    is_dom_exception_name, js_str, native_fn, reject_deferred, resolve_deferred, set_method,
    store_in_refs, type_error,
};
use crate::blob_bindings::{array_buffer_bytes, make_array_buffer, typed_array_bytes};
use crate::runtime::{boa_error_to_js, HostState, JsError};

/// Format 16 random bytes as a UUID v4 (RFC 4122 §3):
/// version nibble `0100`, variant top bits `10`, lowercase
/// hex, `8-4-4-4-12`. Pure Rust.
pub(crate) fn format_uuid_v4(bytes: &[u8; 16]) -> String {
    let mut b = *bytes;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex = |n: u8| format!("{n:02x}");
    format!(
        "{}{}{}{}-{}{}-{}{}-{}{}-{}{}{}{}{}{}",
        hex(b[0]),
        hex(b[1]),
        hex(b[2]),
        hex(b[3]),
        hex(b[4]),
        hex(b[5]),
        hex(b[6]),
        hex(b[7]),
        hex(b[8]),
        hex(b[9]),
        hex(b[10]),
        hex(b[11]),
        hex(b[12]),
        hex(b[13]),
        hex(b[14]),
        hex(b[15]),
    )
}

/// Build a real `Error` object with an own `name` (the M83
/// `abort_error` shape).
fn named_error(ctx: &mut Context, name: &str, message: &str) -> Result<BoaValue, BoaError> {
    // M175: a DOMException name routes to a real
    // `DOMException` (shared `is_dom_exception_name`
    // rule — `SyntaxError` / `RangeError` / `TypeError`
    // keep the named-`Error` shape).
    if is_dom_exception_name(name) {
        return construct_dom_exception(ctx, name, message);
    }
    let error_ctor = ctx.intrinsics().constructors().error().constructor();
    let Some(func) = JsFunction::from_object(error_ctor) else {
        return Err(type_error("Error constructor missing"));
    };
    let obj = func.construct(&[js_str(message)], None, ctx)?;
    let _ = obj.set(js_string!("name"), js_str(name), false, ctx);
    Ok(BoaValue::from(obj))
}

/// Throw a named `Error` (via `from_opaque`, so the thrown
/// value's `.name` reads as the spec name).
fn throw_named(ctx: &mut Context, name: &str, message: &str) -> BoaError {
    match named_error(ctx, name, message) {
        Ok(value) => BoaError::from_opaque(value),
        Err(e) => e,
    }
}

/// The live per-tab secure-context check. M203 A200-M9:
/// the ONE definition (`bindings::is_secure_context` →
/// `veyra_core::is_secure_context_url`), shared with
/// `window.isSecureContext` and clipboard — the M84-local
/// definition that diverged on about:/file: is gone.
fn secure_document(state: &Rc<RefCell<HostState>>) -> bool {
    crate::bindings::is_secure_context(state)
}

/// `crypto.getRandomValues(typedArray)` — fills the caller's
/// array in place (same-kind source view + `set_values`,
/// §0.1) and returns the same object. Not secure-gated.
fn get_random_values(args: &[BoaValue], ctx: &mut Context) -> Result<BoaValue, BoaError> {
    let Some(arg) = args.first() else {
        return Err(type_error("getRandomValues requires 1 argument"));
    };
    let Some(obj) = arg.as_object() else {
        return Err(type_error("getRandomValues argument is not an object"));
    };
    let Ok(typed) = JsTypedArray::from_object(obj.clone()) else {
        return Err(throw_named(
            ctx,
            "TypeMismatchError",
            "getRandomValues argument is not an integer TypedArray",
        ));
    };
    let Some(kind) = typed.kind() else {
        return Err(throw_named(
            ctx,
            "TypeMismatchError",
            "getRandomValues argument is not an integer TypedArray",
        ));
    };
    if matches!(
        kind,
        TypedArrayKind::Float16 | TypedArrayKind::Float32 | TypedArrayKind::Float64
    ) {
        return Err(throw_named(
            ctx,
            "TypeMismatchError",
            "getRandomValues does not accept floating-point TypedArrays",
        ));
    }
    let byte_len = typed.byte_length(ctx)?;
    if byte_len > 65_536 {
        return Err(throw_named(
            ctx,
            "QuotaExceededError",
            "getRandomValues byteLength exceeds 65536",
        ));
    }
    let mut bytes = vec![0u8; byte_len];
    getrandom::fill(&mut bytes)
        .map_err(|_| throw_named(ctx, "OperationError", "no OS random source available"))?;
    let block = AlignedVec::from_iter(0, bytes.iter().copied());
    let buffer = JsArrayBuffer::from_byte_block(block, ctx)?;
    let source: BoaValue = match kind {
        TypedArrayKind::Int8 => JsInt8Array::from_array_buffer(buffer, ctx)?.into(),
        TypedArrayKind::Uint8 => JsUint8Array::from_array_buffer(buffer, ctx)?.into(),
        TypedArrayKind::Uint8Clamped => {
            JsUint8ClampedArray::from_array_buffer(buffer, ctx)?.into()
        }
        TypedArrayKind::Int16 => JsInt16Array::from_array_buffer(buffer, ctx)?.into(),
        TypedArrayKind::Uint16 => JsUint16Array::from_array_buffer(buffer, ctx)?.into(),
        TypedArrayKind::Int32 => JsInt32Array::from_array_buffer(buffer, ctx)?.into(),
        TypedArrayKind::Uint32 => JsUint32Array::from_array_buffer(buffer, ctx)?.into(),
        TypedArrayKind::BigInt64 => JsBigInt64Array::from_array_buffer(buffer, ctx)?.into(),
        TypedArrayKind::BigUint64 => JsBigUint64Array::from_array_buffer(buffer, ctx)?.into(),
        // Rejected above; unreachable by construction.
        TypedArrayKind::Float16 | TypedArrayKind::Float32 | TypedArrayKind::Float64 => {
            unreachable!("float kinds are rejected before the fill")
        }
    };
    // Detached buffer → Boa's `set` throws `TypeError`; do
    // not mask it.
    typed.set_values(source, Some(0), ctx)?;
    Ok(arg.clone())
}

/// `crypto.randomUUID()` — 16 OS-random bytes, RFC 4122 v4.
fn random_uuid(ctx: &mut Context) -> Result<BoaValue, BoaError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|_| throw_named(ctx, "OperationError", "no OS random source available"))?;
    Ok(js_str(&format_uuid_v4(&bytes)))
}

/// The algorithm identifier for `digest`: a string, or an
/// object with a string `name`. Anything else is a
/// `TypeError` (not a WebIDL coercion — documented).
fn digest_algorithm(
    arg: Option<&BoaValue>,
    ctx: &mut Context,
) -> Result<String, (&'static str, String)> {
    let Some(arg) = arg else {
        return Err((
            "TypeError",
            "digest requires an algorithm argument".to_string(),
        ));
    };
    if let Some(s) = arg.as_string() {
        return Ok(s.to_std_string_lossy());
    }
    if let Some(obj) = arg.as_object() {
        let name = obj
            .get(js_string!("name"), ctx)
            .map_err(|_| ("TypeError", "digest algorithm has no name".to_string()))?;
        if let Some(s) = name.as_string() {
            return Ok(s.to_std_string_lossy());
        }
        return Err((
            "TypeError",
            "digest algorithm object has no string name".to_string(),
        ));
    }
    Err((
        "TypeError",
        "digest algorithm must be a string or an object".to_string(),
    ))
}

/// Enqueue ONE `GenericJob` that settles a deferred promise
/// with a value computed at drain time (the M81/M83 shape).
/// `compute` returns the resolve value, or the reject reason.
fn schedule_settle<F>(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    id: u64,
    compute: F,
) where
    F: FnOnce(&mut Context) -> Result<BoaValue, BoaValue> + 'static,
{
    let state2 = state.clone();
    let realm = ctx.realm().clone();
    ctx.enqueue_job(
        GenericJob::new(
            move |ctx: &mut Context| {
                match compute(ctx) {
                    Ok(value) => resolve_deferred(ctx, &state2, id, value),
                    Err(reason) => reject_deferred(ctx, &state2, id, reason),
                }
                state2.borrow_mut().host_jobs_run += 1;
                Ok(BoaValue::undefined())
            },
            realm,
        )
        .into(),
    );
}

/// `subtle.digest(algorithm, data)` — hash computed
/// synchronously in Rust; the promise settles through ONE
/// `GenericJob` on `drain_jobs`. Unknown algorithm →
/// `NotSupportedError` rejection; non-BufferSource data →
/// `TypeError` rejection. Only SHA-1/256/384/512 (Tier 2).
fn digest(
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (promise, id) = deferred_promise(ctx, state)?;
    // Outcome decided now (hash is already in memory); the
    // promise settles at drain time.
    let outcome: Result<Vec<u8>, (&'static str, String)> = (|| {
        let name = digest_algorithm(args.first(), ctx)?;
        let data_arg = args.get(1).ok_or((
            "TypeError",
            "digest requires a data argument".to_string(),
        ))?;
        let data = array_buffer_bytes(data_arg)
            .or_else(|| typed_array_bytes(data_arg, ctx))
            .ok_or((
                "TypeError",
                "digest data is not a BufferSource".to_string(),
            ))?;
        let hash: Vec<u8> = match name.as_str() {
            "SHA-1" => Sha1::digest(&data).to_vec(),
            "SHA-256" => Sha256::digest(&data).to_vec(),
            "SHA-384" => Sha384::digest(&data).to_vec(),
            "SHA-512" => Sha512::digest(&data).to_vec(),
            _ => {
                return Err((
                    "NotSupportedError",
                    format!("digest algorithm not supported: {name}"),
                ));
            }
        };
        Ok(hash)
    })();
    schedule_settle(ctx, state, id, move |ctx| match outcome {
        Ok(bytes) => make_array_buffer(&bytes, ctx).map_err(|_| {
            named_error(ctx, "OperationError", "ArrayBuffer construction failed")
                .unwrap_or(BoaValue::undefined())
        }),
        Err((name, message)) => Err(named_error(ctx, name, &message)
            .unwrap_or(BoaValue::undefined())),
    });
    Ok(promise)
}

/// Install the `crypto` object (always — fixed surface).
/// `randomUUID` and `subtle` are getters: `undefined`
/// outside a secure context (§0.2). `new crypto()` throws
/// `TypeError` because the object is not a constructor.
pub(crate) fn install_crypto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // `SubtleCrypto` object — `digest` only; `generateKey`
    // etc. are absent (honest absence). Stored in refs so
    // the getter is same-object.
    let subtle = JsObject::with_object_proto(ctx.intrinsics());
    set_method(&subtle, ctx, state, "digest", 2, |_this, args, state, ctx| {
        digest(args, state, ctx)
    });
    store_in_refs(state, "__crypto_subtle", BoaValue::from(subtle), ctx);

    // `randomUUID` function — stored in refs so the getter
    // is same-object.
    let uuid_fn = native_fn(ctx, "randomUUID", 0, state, |_this, _args, _state, ctx| {
        random_uuid(ctx)
    });
    store_in_refs(state, "__crypto_random_uuid", BoaValue::from(uuid_fn), ctx);

    let crypto = JsObject::with_object_proto(ctx.intrinsics());
    set_method(&crypto, ctx, state, "getRandomValues", 1, |_this, args, _state, ctx| {
        get_random_values(args, ctx)
    });
    let get_uuid = native_fn(ctx, "get randomUUID", 0, state, |_this, _args, state, ctx| {
        Ok(if secure_document(state) {
            get_from_refs(state, "__crypto_random_uuid", ctx)
                .unwrap_or(BoaValue::undefined())
        } else {
            BoaValue::undefined()
        })
    });
    define_accessor(&crypto, "randomUUID", Some(get_uuid), None, ctx)?;
    let get_subtle = native_fn(ctx, "get subtle", 0, state, |_this, _args, state, ctx| {
        Ok(if secure_document(state) {
            get_from_refs(state, "__crypto_subtle", ctx).unwrap_or(BoaValue::undefined())
        } else {
            BoaValue::undefined()
        })
    });
    define_accessor(&crypto, "subtle", Some(get_subtle), None, ctx)?;
    let global = ctx.global_object();
    global
        .set(js_string!("crypto"), crypto, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secure_context_https_and_loopback() {
        assert!(veyra_core::is_secure_context_url("https://example.com/"));
        assert!(veyra_core::is_secure_context_url("https://example.com:8443/x?y#z"));
        assert!(veyra_core::is_secure_context_url("HTTPS://EXAMPLE.COM/"));
        assert!(veyra_core::is_secure_context_url("http://127.0.0.1/"));
        assert!(veyra_core::is_secure_context_url("http://127.0.0.1:9222/page"));
        assert!(veyra_core::is_secure_context_url("http://localhost/"));
        assert!(veyra_core::is_secure_context_url("http://localhost:8080/"));
        assert!(veyra_core::is_secure_context_url("http://LOCALHOST/"));
        assert!(veyra_core::is_secure_context_url("http://[::1]/"));
        assert!(veyra_core::is_secure_context_url("http://[::1]:3000/"));
        assert!(veyra_core::is_secure_context_url("http://user@127.0.0.1/"));
    }

    #[test]
    fn secure_context_not_secure() {
        assert!(!veyra_core::is_secure_context_url("http://example.com/"));
        assert!(!veyra_core::is_secure_context_url("http://example.com:8080/"));
        assert!(!veyra_core::is_secure_context_url("http://192.168.1.1/"));
        assert!(!veyra_core::is_secure_context_url("http://[::2]/"));
        assert!(!veyra_core::is_secure_context_url(""));
        assert!(veyra_core::is_secure_context_url("about:blank"));
        assert!(veyra_core::is_secure_context_url("file:///etc/passwd"));
        assert!(!veyra_core::is_secure_context_url("data:text/plain,hi"));
        assert!(!veyra_core::is_secure_context_url("not a url"));
        assert!(!veyra_core::is_secure_context_url("http://"));
        assert!(!veyra_core::is_secure_context_url("https:example.com"));
    }

    #[test]
    fn uuid_v4_fixed_bytes() {
        // Version nibble forced to 4, variant bits to 10.
        assert_eq!(
            format_uuid_v4(&[
                0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb,
                0xcc, 0xdd, 0xee, 0xff
            ]),
            "00112233-4455-4677-8899-aabbccddeeff"
        );
        assert_eq!(
            format_uuid_v4(&[0xff; 16]),
            "ffffffff-ffff-4fff-bfff-ffffffffffff"
        );
        assert_eq!(
            format_uuid_v4(&[0x00; 16]),
            "00000000-0000-4000-8000-000000000000"
        );
    }
}
