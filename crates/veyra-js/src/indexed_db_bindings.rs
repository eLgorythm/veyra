//! IndexedDB bindings (M51): `window.indexedDB` — a real,
//! in-memory implementation over `crate::indexed_db::IdbMaps`.
//!
//! The driver contract (Playwright 1.65.0's injected
//! `StorageScript`, read from `coreBundle.js`) is the design
//! driver: restore calls `indexedDB.databases()` (a real
//! `Promise`), `deleteDatabase(name)` per listed db (NOT
//! awaited), then per db `indexedDB.open(name, version)` with
//! an `upgradeneeded` listener that calls
//! `createObjectStore` / `createIndex`, awaits the open
//! request via `addEventListener("success"/"error")`, reads
//! `db.objectStoreNames` (spread AND passed to
//! `db.transaction(...)` — so it is a real JS `Array`),
//! and `add(value, key)`s the records. Collect opens with no
//! version, reads `objectStoreNames`, `objectStore.keyPath`
//! (`null` when absent), `getAllKeys()` + `get(key)` per key,
//! and `indexNames` + `index(name)` (`name` / `keyPath` /
//! `multiEntry` / `unique`).
//!
//! ## Async shape (load-bearing)
//!
//! Mutations are applied to the Rust store SYNCHRONOUSLY at
//! call time; only the request's `success` / `error` event
//! fires on a LATER turn (a Boa `GenericJob`, the M23
//! pattern, drained by `drain_jobs` / the M35 tick-pump). A
//! synchronously resolved request would break the driver's
//! `_idbRequestToPromise` ordering (it attaches listeners
//! after `open()` returns) — and the synchronous mutation is
//! what makes the restore prologue's un-awaited
//! `deleteDatabase` deterministic: the next `open()` already
//! sees the database gone, so `upgradeneeded` always fires.
//!
//! ## GC safety
//!
//! Same discipline as `bindings.rs`: native data holds only
//! plain Rust data (`IdbValue` clones, key strings, numeric
//! ref ids) — never a `JsValue` / `JsObject`. Every live JS
//! object the host must keep (request / db / transaction /
//! cursor objects, listener callbacks) lives as a property of
//! the `__veyra_refs` root object and is looked up by key
//! inside the call. Values are cloned at the boundary (see
//! `indexed_db.rs` module docs for why by-reference storage
//! would be wrong across navigations).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use boa_engine::job::GenericJob;
use boa_engine::{
    js_string, Context, JsError as BoaError, JsNativeError, JsObject, JsString,
    JsValue as BoaValue,
};
use boa_engine::object::{
    builtins::{JsArray, JsArrayBuffer, JsFunction, JsTypedArray},
    ObjectInitializer,
};
use boa_engine::property::PropertyKey;
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use crate::bindings::{
    arg_string, build_abstract_constructor, call_stored_callback_thrown, construct_dom_exception,
    define_accessor, define_data, get_from_refs, js_bool, js_str, make_native, native_fn,
    next_ref_id, parse_event_init, promise_resolve, refs_object, set_method, store_in_refs,
    this_event_state, this_is_constructed, throw_dom_exception, type_error, wrap_event,
    wrap_event_with_proto, EventState,
};
use crate::indexed_db::{
    value_to_key, IdbIndex, IdbKey, IdbKeyRange, IdbOpError, IdbOrigin, IdbValue, KeyPath,
    MAX_IDB_DATABASES_PER_ORIGIN, MAX_IDB_INDEXES_PER_STORE, MAX_IDB_STORES_PER_DB,
};
use crate::runtime::{HostState, JsError};
use crate::storage::origin_of;

/// A spec error value (M175): a DOMException name builds a
/// real `DOMException` (name + bare message — the M24
/// `"Name: message"` `TypeError` spelling is gone); a
/// pure-JS name (`TypeError`) keeps the old `TypeError`
/// whose message carries the name.
fn named_error(ctx: &mut Context, name: &str, message: impl Into<String>) -> BoaError {
    let message = message.into();
    if crate::bindings::is_dom_exception_name(name) {
        return throw_dom_exception(ctx, name, &message);
    }
    type_error(format!("{name}: {message}"))
}

fn clone_error(ctx: &mut Context, message: impl Into<String>) -> BoaError {
    named_error(ctx, "DataCloneError", message)
}

/// Resolve the origin's IndexedDB handle: the installed hook +
/// the document's origin (opaque → `SecurityError`, no hook →
/// `TypeError`), never a fake empty factory (M49 precedent).
fn idb_origin(ctx: &mut Context, state: &Rc<RefCell<HostState>>) -> Result<IdbOrigin, BoaError> {
    let (hook, origin) = {
        let borrowed = state.borrow();
        let shared = borrowed.shared.borrow();
        let origin = shared
            .document_url
            .as_deref()
            .and_then(origin_of)
            .map(|s| s.to_string());
        (shared.idb_hook.clone(), origin)
    };
    let Some(origin) = origin else {
        return Err(throw_dom_exception(
            ctx,
            "SecurityError",
            "indexedDB is not available for opaque origins",
        ));
    };
    let Some(hook) = hook else {
        return Err(type_error(
            "indexedDB requires a storage engine (no storage hook installed)",
        ));
    };
    Ok(hook(&origin))
}

/// Read one own property of an object (missing → `undefined`,
/// never an error — getters that throw propagate).
fn get_prop(obj: &JsObject, name: &str, ctx: &mut Context) -> Result<BoaValue, BoaError> {
    obj.get(JsString::from(name), ctx)
}

fn get_bool_prop(obj: &JsObject, name: &str, ctx: &mut Context) -> Result<bool, BoaError> {
    let value = get_prop(obj, name, ctx)?;
    Ok(value.as_boolean().unwrap_or(false))
}

// ---------------------------------------------------------------------------
// Value conversion (Boa <-> IdbValue, Boa <-> IdbKey)
// ---------------------------------------------------------------------------

/// Maximum clone depth (structured clone would recurse
/// further, but a hostile page must not blow the Rust stack).
const IDB_CLONE_MAX_DEPTH: usize = 64;

/// Convert a JS value to a stored `IdbValue` — M196 full
/// structured clone (see `indexed_db.rs` module docs).
/// Functions and symbols are rejected with a `DataCloneError`;
/// class instances (incl. `Error`) clone as their own
/// enumerable properties (documented approximation).
/// Clone a JS value into an `IdbValue` (M57: reused by
/// `history.pushState` / `replaceState` — do NOT write a second
/// converter; the clone boundary is the structured-clone
/// boundary for history state too). M196: full structured
/// clone — BigInt, Map, Set, RegExp, typed arrays, DataView,
/// Blob/File, and circular/shared references with identity
/// preserved. Functions and symbols still throw
/// `DataCloneError`.
pub(crate) fn clone_js_value(value: &BoaValue, ctx: &mut Context) -> Result<IdbValue, BoaError> {
    let mut memo: Vec<(JsObject, u32)> = Vec::new();
    boa_to_idb_value(value, ctx, 0, &mut memo)
}

fn boa_to_idb_value(
    value: &BoaValue,
    ctx: &mut Context,
    depth: usize,
    memo: &mut Vec<(JsObject, u32)>,
) -> Result<IdbValue, BoaError> {
    if value.is_undefined() {
        return Ok(IdbValue::Undefined);
    }
    if value.is_null() {
        return Ok(IdbValue::Null);
    }
    if let Some(b) = value.as_boolean() {
        return Ok(IdbValue::Bool(b));
    }
    if let Some(n) = value.as_number() {
        return Ok(IdbValue::Number(n));
    }
    if let Some(s) = value.as_string() {
        return Ok(IdbValue::String(s.to_std_string_lossy()));
    }
    if let Some(big) = value.as_bigint() {
        return Ok(IdbValue::BigInt(big.to_string_radix(10)));
    }
    if value.is_symbol() {
        return Err(clone_error(ctx, "symbols cannot be cloned"));
    }
    let Some(obj) = value.as_object() else {
        return Err(clone_error(ctx, "value could not be cloned"));
    };
    if obj.is_callable() {
        return Err(clone_error(ctx, "functions cannot be cloned"));
    }
    if depth >= IDB_CLONE_MAX_DEPTH {
        return Err(clone_error(ctx, "value is too deeply nested"));
    }
    // M196 identity: a repeat occurrence (shared ref or cycle
    // back-edge) is a `Ref` to the first occurrence's id.
    if let Some((_, id)) = memo.iter().find(|(seen, _)| *seen == obj) {
        return Ok(IdbValue::Ref(*id));
    }
    // Ids are globally unique, not per-graph: separately
    // cloned graphs get combined at reconstruction time
    // (IDB `getAll` builds one array of stored records), and
    // per-graph ids starting at 0 would collide in the
    // reconstruction memo (M196 regression: Ann,Ann,Ann).
    static NEXT_CLONE_ID: std::sync::atomic::AtomicU32 =
        std::sync::atomic::AtomicU32::new(1);
    let id = NEXT_CLONE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    memo.push((obj.clone(), id));
    let inner = boa_object_to_idb(&obj, ctx, depth, memo)?;
    Ok(IdbValue::Shared(id, Box::new(inner)))
}

/// Convert one (first-occurrence) object node. The caller has
/// already memoised it, so children that point back at it
/// become `Ref`s.
fn boa_object_to_idb(
    obj: &JsObject,
    ctx: &mut Context,
    depth: usize,
    memo: &mut Vec<(JsObject, u32)>,
) -> Result<IdbValue, BoaError> {
    // M197: `DOMException` (host brand own property, M175) —
    // checked before Error (a DOMException is not an Error).
    if obj
        .get(js_string!("__dom_exception"), ctx)
        .map(|v| v.as_boolean() == Some(true))
        .unwrap_or(false)
    {
        let name = get_prop(obj, "name", ctx)?
            .as_string()
            .map(|s| s.to_std_string_lossy())
            .unwrap_or_else(|| "Error".to_string());
        let message = get_prop(obj, "message", ctx)?
            .as_string()
            .map(|s| s.to_std_string_lossy())
            .unwrap_or_default();
        return Ok(IdbValue::DomException { name, message });
    }
    // M197: `Error` (exact native-data brand check). Spec
    // structured clone: name kept only for the known native
    // names, else "Error"; message + stack travel.
    if obj.is::<boa_engine::builtins::error::Error>() {
        let raw_name = get_prop(obj, "name", ctx)?
            .as_string()
            .map(|s| s.to_std_string_lossy())
            .unwrap_or_else(|| "Error".to_string());
        let name = if matches!(
            raw_name.as_str(),
            "Error"
                | "EvalError"
                | "RangeError"
                | "ReferenceError"
                | "SyntaxError"
                | "TypeError"
                | "URIError"
                | "AggregateError"
        ) {
            raw_name
        } else {
            "Error".to_string()
        };
        let message = get_prop(obj, "message", ctx)?
            .as_string()
            .map(|s| s.to_std_string_lossy())
            .unwrap_or_default();
        let stack = get_prop(obj, "stack", ctx)
            .ok()
            .and_then(|v| v.as_string().map(|s| s.to_std_string_lossy()));
        return Ok(IdbValue::Error {
            name,
            message,
            stack,
        });
    }
    // `Date` (exact native-data check) → its time value.
    if obj.is::<boa_engine::builtins::date::Date>() {
        let get_time = get_prop(obj, "getTime", ctx)?;
        let Some(func) = get_time.as_object().and_then(JsFunction::from_object) else {
            return Err(clone_error(ctx, "Date without getTime"));
        };
        let ms = func.call(&BoaValue::from(obj.clone()), &[], ctx)?;
        let Some(n) = ms.as_number() else {
            return Err(clone_error(ctx, "Date.getTime did not return a number"));
        };
        return Ok(IdbValue::Date(n));
    }
    // `RegExp` (exact brand check; source/flags via the
    // prototype getters — Boa keeps the fields pub(crate), so
    // an own-property shadow would be read instead: recorded
    // deviation). `lastIndex` is not cloned (spec: 0).
    if obj.is::<boa_engine::builtins::regexp::RegExp>() {
        let source = get_prop(obj, "source", ctx)?
            .as_string()
            .map(|s| s.to_std_string_lossy())
            .unwrap_or_default();
        let flags = get_prop(obj, "flags", ctx)?
            .as_string()
            .map(|s| s.to_std_string_lossy())
            .unwrap_or_default();
        return Ok(IdbValue::RegExp { source, flags });
    }
    // `Map` (exact brand check on the ordered-map data).
    // Entries are copied out before recursing: recursion can
    // run user getters, which must not mutate the map under
    // iteration.
    if let Some(map) = obj.downcast_ref::<boa_engine::builtins::map::ordered_map::OrderedMap<BoaValue>>() {
        let entries: Vec<(BoaValue, BoaValue)> =
            map.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        drop(map);
        let mut out = Vec::with_capacity(entries.len());
        for (k, v) in &entries {
            out.push((
                boa_to_idb_value(k, ctx, depth + 1, memo)?,
                boa_to_idb_value(v, ctx, depth + 1, memo)?,
            ));
        }
        return Ok(IdbValue::Map(out));
    }
    // `Set` (exact brand check, same copy-first discipline).
    if let Some(mut set) = obj.downcast_ref::<boa_engine::builtins::set::ordered_set::OrderedSet>() {
        let values: Vec<BoaValue> = set.iter().cloned().collect();
        drop(set);
        let mut out = Vec::with_capacity(values.len());
        for v in &values {
            out.push(boa_to_idb_value(v, ctx, depth + 1, memo)?);
        }
        return Ok(IdbValue::Set(out));
    }
    // `Blob` / `File` (host native data, M83/M195).
    if let Some(blob) = crate::blob_bindings::blob_of(&BoaValue::from(obj.clone())) {
        return Ok(IdbValue::Blob {
            bytes: (*blob.bytes).clone(),
            type_: blob.type_,
            file: blob.file,
        });
    }
    // `ArrayBuffer` (exact check) → its bytes. A detached
    // buffer clones as empty (its data is gone).
    if let Ok(buffer) = JsArrayBuffer::from_object(obj.clone()) {
        let bytes = buffer.data().map(|d| d.to_vec()).unwrap_or_default();
        return Ok(IdbValue::Bytes(bytes));
    }
    // Typed arrays → view kind + the buffer node (shared, so
    // sibling views and the buffer itself stay one buffer).
    if let Ok(typed) = JsTypedArray::from_object(obj.clone()) {
        let kind = typed
            .kind()
            .map(|k| typed_array_kind_name(k).to_string())
            .unwrap_or_else(|| "Uint8Array".to_string());
        let offset = typed.byte_offset(ctx).unwrap_or(0);
        let byte_len = typed.byte_length(ctx).unwrap_or(0);
        let length = byte_len / typed_array_element_size(&kind);
        let buffer_value = typed.buffer(ctx)?;
        let buffer = boa_to_idb_value(&buffer_value, ctx, depth + 1, memo)?;
        return Ok(IdbValue::TypedArray {
            kind,
            buffer: Box::new(buffer),
            byte_offset: offset,
            length,
        });
    }
    // `DataView` (exact brand check; buffer/offset/length via
    // properties — Boa's fields are pub(crate)).
    if obj.is::<boa_engine::builtins::dataview::DataView>() {
        let buffer_value = get_prop(obj, "buffer", ctx)?;
        let offset = get_prop(obj, "byteOffset", ctx)?
            .as_number()
            .unwrap_or(0.0)
            .max(0.0) as usize;
        let byte_length = get_prop(obj, "byteLength", ctx)?
            .as_number()
            .unwrap_or(0.0)
            .max(0.0) as usize;
        let buffer = boa_to_idb_value(&buffer_value, ctx, depth + 1, memo)?;
        return Ok(IdbValue::DataView {
            buffer: Box::new(buffer),
            byte_offset: offset,
            byte_length,
        });
    }
    if obj.is_array() {
        let len = get_prop(obj, "length", ctx)?
            .as_number()
            .unwrap_or(0.0)
            .max(0.0) as usize;
        let mut items = Vec::with_capacity(len);
        for i in 0..len {
            let item = obj.get(JsString::from(i.to_string()), ctx)?;
            items.push(boa_to_idb_value(&item, ctx, depth + 1, memo)?);
        }
        Ok(IdbValue::Array(items))
    } else {
        let mut props = Vec::new();
        for key in obj.own_property_keys(ctx)? {
            let PropertyKey::String(name) = key else {
                continue;
            };
            let item = obj.get(name.clone(), ctx)?;
            props.push((
                name.to_std_string_lossy(),
                boa_to_idb_value(&item, ctx, depth + 1, memo)?,
            ));
        }
        Ok(IdbValue::Object(props))
    }
}

fn typed_array_kind_name(kind: boa_engine::builtins::typed_array::TypedArrayKind) -> &'static str {
    use boa_engine::builtins::typed_array::TypedArrayKind as K;
    match kind {
        K::Int8 => "Int8Array",
        K::Uint8 => "Uint8Array",
        K::Uint8Clamped => "Uint8ClampedArray",
        K::Int16 => "Int16Array",
        K::Uint16 => "Uint16Array",
        K::Int32 => "Int32Array",
        K::Uint32 => "Uint32Array",
        K::BigInt64 => "BigInt64Array",
        K::BigUint64 => "BigUint64Array",
        K::Float16 => "Float16Array",
        K::Float32 => "Float32Array",
        K::Float64 => "Float64Array",
    }
}

fn typed_array_element_size(kind: &str) -> usize {
    match kind {
        "Int8Array" | "Uint8Array" | "Uint8ClampedArray" => 1,
        "Int16Array" | "Uint16Array" | "Float16Array" => 2,
        "Int32Array" | "Uint32Array" | "Float32Array" => 4,
        _ => 8,
    }
}

/// Rebuild a JS value from a stored `IdbValue` — FRESH objects
/// in the current realm on every call (Chrome's structured
/// clone does the same observably), with M196 identity:
/// `Shared` nodes are memoised before their children fill, so
/// cycles and diamonds reconstruct as one object.
/// Reverse of `boa_to_idb_value` (M57: reused by the
/// `history.state` getter — same conversion, no second copy).
pub(crate) fn idb_value_to_boa(value: &IdbValue, ctx: &mut Context) -> Result<BoaValue, BoaError> {
    let mut memo: std::collections::HashMap<u32, BoaValue> = std::collections::HashMap::new();
    idb_to_boa(value, ctx, &mut memo)
}

fn construct_global(
    ctx: &mut Context,
    name: &str,
    args: &[BoaValue],
) -> Result<JsObject, BoaError> {
    let global = ctx.global_object();
    let ctor = global.get(JsString::from(name), ctx)?;
    let Some(ctor_obj) = ctor.as_object() else {
        return Err(type_error(format!("{name} constructor missing")));
    };
    ctor_obj.construct(args, None, ctx)
}

fn idb_to_boa(
    value: &IdbValue,
    ctx: &mut Context,
    memo: &mut std::collections::HashMap<u32, BoaValue>,
) -> Result<BoaValue, BoaError> {
    match value {
        IdbValue::Undefined => Ok(BoaValue::undefined()),
        IdbValue::Null => Ok(BoaValue::null()),
        IdbValue::Bool(b) => Ok(BoaValue::from(*b)),
        IdbValue::Number(n) => Ok(BoaValue::from(*n)),
        IdbValue::String(s) => Ok(js_str(s)),
        IdbValue::BigInt(s) => {
            let big = boa_engine::JsBigInt::from_string_radix(s, 10)
                .ok_or_else(|| type_error("stored BigInt did not parse"))?;
            Ok(BoaValue::new(big))
        }
        IdbValue::Ref(id) => memo
            .get(id)
            .cloned()
            .ok_or_else(|| type_error("clone graph Ref without definition")),
        IdbValue::Shared(id, inner) => {
            if let Some(existing) = memo.get(id) {
                return Ok(existing.clone());
            }
            idb_shared_to_boa(*id, inner, ctx, memo)
        }
        // Bare (unwrapped) nodes only come from key extraction /
        // hand-built values; reconstruct without identity.
        other => idb_shared_to_boa(u32::MAX, other, ctx, memo),
    }
}

/// Reconstruct one object node, registering it in `memo`
/// BEFORE filling children (two-phase: shell first, fill
/// second) so back-edges resolve to the shell.
fn idb_shared_to_boa(
    id: u32,
    value: &IdbValue,
    ctx: &mut Context,
    memo: &mut std::collections::HashMap<u32, BoaValue>,
) -> Result<BoaValue, BoaError> {
    let register = |memo: &mut std::collections::HashMap<u32, BoaValue>, v: &BoaValue| {
        if id != u32::MAX {
            memo.insert(id, v.clone());
        }
    };
    match value {
        IdbValue::Error {
            name,
            message,
            stack,
        } => {
            let ctor = if matches!(
                name.as_str(),
                "EvalError"
                    | "RangeError"
                    | "ReferenceError"
                    | "SyntaxError"
                    | "TypeError"
                    | "URIError"
                    | "AggregateError"
            ) {
                name.as_str()
            } else {
                "Error"
            };
            let obj = construct_global(ctx, ctor, &[js_str(message)])?;
            let _ = obj.set(js_string!("name"), js_str(name), false, ctx);
            if let Some(stack) = stack {
                let _ = obj.set(js_string!("stack"), js_str(stack), false, ctx);
            }
            let v = BoaValue::from(obj);
            register(memo, &v);
            Ok(v)
        }
        IdbValue::DomException { name, message } => {
            let v = crate::bindings::construct_dom_exception(ctx, name, message)?;
            register(memo, &v);
            Ok(v)
        }
        IdbValue::Date(ms) => {
            let date = construct_global(ctx, "Date", &[BoaValue::from(*ms)])?;
            let v = BoaValue::from(date);
            register(memo, &v);
            Ok(v)
        }
        IdbValue::RegExp { source, flags } => {
            let re = construct_global(ctx, "RegExp", &[js_str(source), js_str(flags)])?;
            let v = BoaValue::from(re);
            register(memo, &v);
            Ok(v)
        }
        IdbValue::Bytes(bytes) => {
            // M196: build the buffer directly — no eval of a
            // giant byte-list literal for large buffers.
            let buffer = JsArrayBuffer::new(bytes.len(), ctx)
                .map_err(|_| type_error("ArrayBuffer allocation failed"))?;
            if let Some(mut data) = buffer.data_mut() {
                data.copy_from_slice(bytes);
            }
            let v = BoaValue::from(buffer);
            register(memo, &v);
            Ok(v)
        }
        IdbValue::Blob { bytes, type_, file } => {
            let buffer = JsArrayBuffer::new(bytes.len(), ctx)
                .map_err(|_| type_error("ArrayBuffer allocation failed"))?;
            if let Some(mut data) = buffer.data_mut() {
                data.copy_from_slice(bytes);
            }
            let parts = JsArray::from_iter([BoaValue::from(buffer)], ctx);
            let opts = ObjectInitializer::new(ctx).build();
            let _ = opts.set(js_string!("type"), js_str(type_), false, ctx);
            let obj = match file {
                Some((name, last_modified)) => {
                    let _ = opts.set(
                        js_string!("lastModified"),
                        BoaValue::from(*last_modified),
                        false,
                        ctx,
                    );
                    construct_global(
                        ctx,
                        "File",
                        &[BoaValue::from(parts), js_str(name), BoaValue::from(opts)],
                    )?
                }
                None => construct_global(
                    ctx,
                    "Blob",
                    &[BoaValue::from(parts), BoaValue::from(opts)],
                )?,
            };
            let v = BoaValue::from(obj);
            register(memo, &v);
            Ok(v)
        }
        IdbValue::TypedArray {
            kind,
            buffer,
            byte_offset,
            length,
        } => {
            let buffer_value = idb_to_boa(buffer, ctx, memo)?;
            let view = construct_global(
                ctx,
                kind,
                &[
                    buffer_value,
                    BoaValue::from(*byte_offset as f64),
                    BoaValue::from(*length as f64),
                ],
            )?;
            let v = BoaValue::from(view);
            register(memo, &v);
            Ok(v)
        }
        IdbValue::DataView {
            buffer,
            byte_offset,
            byte_length,
        } => {
            let buffer_value = idb_to_boa(buffer, ctx, memo)?;
            let view = construct_global(
                ctx,
                "DataView",
                &[
                    buffer_value,
                    BoaValue::from(*byte_offset as f64),
                    BoaValue::from(*byte_length as f64),
                ],
            )?;
            let v = BoaValue::from(view);
            register(memo, &v);
            Ok(v)
        }
        IdbValue::Array(items) => {
            let shell = JsArray::new(ctx).map_err(|_| type_error("Array allocation failed"))?;
            let v = BoaValue::from(shell.clone());
            register(memo, &v);
            for (i, item) in items.iter().enumerate() {
                let item_value = idb_to_boa(item, ctx, memo)?;
                let _ = shell.set(JsString::from(i.to_string()), item_value, false, ctx);
            }
            // Preserve length when trailing items are holes the
            // set() calls already covered; explicit for safety.
            let _ = shell.set(
                js_string!("length"),
                BoaValue::from(items.len() as f64),
                false,
                ctx,
            );
            Ok(v)
        }
        IdbValue::Object(props) => {
            let shell = ObjectInitializer::new(ctx).build();
            let v = BoaValue::from(shell.clone());
            register(memo, &v);
            for (name, item) in props {
                let item_value = idb_to_boa(item, ctx, memo)?;
                let _ = shell.set(JsString::from(name.as_str()), item_value, false, ctx);
            }
            Ok(v)
        }
        IdbValue::Map(entries) => {
            let mut shell = construct_global(ctx, "Map", &[])?;
            let v = BoaValue::from(shell.clone());
            register(memo, &v);
            for (k, val) in entries {
                let key = idb_to_boa(k, ctx, memo)?;
                let item = idb_to_boa(val, ctx, memo)?;
                if let Some(mut map) = shell
                    .downcast_mut::<boa_engine::builtins::map::ordered_map::OrderedMap<BoaValue>>()
                {
                    map.insert(key, item);
                }
            }
            Ok(v)
        }
        IdbValue::Set(values) => {
            let mut shell = construct_global(ctx, "Set", &[])?;
            let v = BoaValue::from(shell.clone());
            register(memo, &v);
            for item in values {
                let item_value = idb_to_boa(item, ctx, memo)?;
                if let Some(mut set) =
                    shell.downcast_mut::<boa_engine::builtins::set::ordered_set::OrderedSet>()
                {
                    set.add(item_value);
                }
            }
            Ok(v)
        }
        // Leaves reached via the bare-node path.
        IdbValue::Undefined
        | IdbValue::Null
        | IdbValue::Bool(_)
        | IdbValue::Number(_)
        | IdbValue::String(_)
        | IdbValue::BigInt(_)
        | IdbValue::Ref(_)
        | IdbValue::Shared(_, _) => idb_to_boa(value, ctx, memo),
    }
}

/// Convert a JS value to a key, or `DataError` when it is not
/// a valid key.
fn boa_to_idb_key(value: &BoaValue, ctx: &mut Context) -> Result<IdbKey, BoaError> {
    let converted = clone_js_value(value, ctx)
        .map_err(|_| named_error(ctx, "DataError", "The key is not a valid IndexedDB key"))?;
    value_to_key(&converted)
        .ok_or_else(|| named_error(ctx, "DataError", "The key is not a valid IndexedDB key"))
}

/// A key back to a stored value (for `add` results,
/// `getAllKeys`, cursor keys).
fn idb_key_to_value(key: &IdbKey) -> IdbValue {
    match key {
        IdbKey::Number(n) => IdbValue::Number(*n),
        IdbKey::Date(ms) => IdbValue::Date(*ms),
        IdbKey::String(s) => IdbValue::String(s.clone()),
        IdbKey::Binary(b) => IdbValue::Bytes(b.clone()),
        IdbKey::Array(items) => IdbValue::Array(items.iter().map(idb_key_to_value).collect()),
    }
}

/// Parse a `keyPath` argument: a string, an array of strings,
/// or `null` / `undefined` (no keyPath). Anything else is a
/// `DataError`.
fn parse_key_path(value: &BoaValue, ctx: &mut Context) -> Result<Option<KeyPath>, BoaError> {
    if value.is_undefined() || value.is_null() {
        return Ok(None);
    }
    if let Some(s) = value.as_string() {
        let path = s.to_std_string_lossy();
        if path.is_empty() {
            return Err(named_error(ctx, "DataError", "The keyPath must not be empty"));
        }
        return Ok(Some(KeyPath::Single(path)));
    }
    let Some(obj) = value.as_object() else {
        return Err(named_error(ctx, "DataError", "Invalid keyPath"));
    };
    if !obj.is_array() {
        return Err(named_error(ctx, "DataError", "Invalid keyPath"));
    }
    let len = get_prop(&obj, "length", ctx)?
        .as_number()
        .unwrap_or(0.0)
        .max(0.0) as usize;
    if len == 0 {
        return Err(named_error(ctx, "DataError", "The keyPath must not be empty"));
    }
    let mut paths = Vec::with_capacity(len);
    for i in 0..len {
        let item = obj.get(JsString::from(i.to_string()), ctx)?;
        let Some(s) = item.as_string() else {
            return Err(named_error(ctx, "DataError", "Invalid keyPath element"));
        };
        let path = s.to_std_string_lossy();
        if path.is_empty() {
            return Err(named_error(ctx, "DataError", "The keyPath must not be empty"));
        }
        paths.push(path);
    }
    Ok(Some(KeyPath::Array(paths)))
}

// ---------------------------------------------------------------------------
// Native data (all plain Rust data — see the module docs)
// ---------------------------------------------------------------------------

/// The result a request carries once it completes.
#[derive(Debug, Clone)]
pub(crate) enum IdbRequestResult {
    Undefined,
    Null,
    Value(IdbValue),
    /// The database wrapper lives in `__veyra_refs` under
    /// `__idb_db_<request id>`.
    Db,
    /// The cursor wrapper lives in `__veyra_refs` under
    /// `__idb_cursor_<request id>`.
    Cursor,
}

/// Mutable state of one `IDBRequest` JS object.
#[derive(Debug)]
pub(crate) struct IdbRequestState {
    pub id: u64,
    pub done: bool,
    pub result: IdbRequestResult,
    pub error: Option<(String, String)>,
    pub listeners: Vec<(String, u64, bool)>,
    pub on_success: Option<u64>,
    pub on_error: Option<u64>,
    pub on_upgrade: Option<u64>,
    /// M231: `IDBOpenDBRequest.onblocked` handler ref id.
    pub on_blocked: Option<u64>,
    /// The transaction this request belongs to (pending
    /// counting + completion). `None` for `open` /
    /// `deleteDatabase` requests.
    pub tx: Option<Rc<RefCell<IdbTxState>>>,
    /// For `open` requests that upgrade: (old version, new
    /// version, the versionchange transaction).
    pub upgrade: Option<(u64, u64, Rc<RefCell<IdbTxState>>)>,
    /// True only while the `upgradeneeded` event dispatches —
    /// `request.transaction` reads it.
    pub upgrade_active: bool,
    /// `true` for a cursor request: the transaction's pending
    /// count is held until the cursor is exhausted (result
    /// `Null`), so the transaction stays alive across
    /// `continue()` calls.
    pub cursor_held: bool,
    /// `__veyra_refs` key of the request's source object
    /// (store / index), if any.
    pub source_key: Option<String>,
}

#[derive(Debug)]
pub(crate) struct IdbRequestData {
    pub state: Rc<RefCell<IdbRequestState>>,
}

unsafe impl Trace for IdbRequestData {
    custom_trace!(this, _mark, {});
}

impl Finalize for IdbRequestData {}

impl JsData for IdbRequestData {}

/// Mutable state of one `IDBTransaction` JS object.
#[derive(Debug)]
pub(crate) struct IdbTxState {
    pub id: u64,
    pub db_name: String,
    pub store_names: Vec<String>,
    pub mode: String,
    pub versionchange: bool,
    pub pending: usize,
    pub active: bool,
    pub error: Option<(String, String)>,
    pub listeners: Vec<(String, u64, bool)>,
    pub on_complete: Option<u64>,
    pub on_error: Option<u64>,
    pub on_abort: Option<u64>,
    /// `__veyra_refs` key of the database wrapper this
    /// transaction belongs to (for the `db` accessor).
    pub db_key: String,
}

#[derive(Debug)]
pub(crate) struct IdbTxData {
    pub state: Rc<RefCell<IdbTxState>>,
}

unsafe impl Trace for IdbTxData {
    custom_trace!(this, _mark, {});
}

impl Finalize for IdbTxData {}

impl JsData for IdbTxData {}

/// One `IDBDatabase` JS object: its name + whether `close()`
/// was called (per connection, not per database).
#[derive(Debug, Clone)]
pub(crate) struct IdbDbData {
    pub name: String,
    /// M231: connection id (= the open request's id); keys
    /// the realm's connection registry entry.
    pub conn_id: u64,
    pub closed: Rc<Cell<bool>>,
    /// M231: true once the open request succeeded — only
    /// established connections receive `versionchange` and
    /// block upgrades/deletes.
    pub established: Rc<Cell<bool>>,
    /// M221: `IDBDatabase` is an `EventTarget` — listeners +
    /// `on*` handler ref ids, the request/tx shape.
    pub listeners: Rc<RefCell<Vec<(String, u64, bool)>>>,
    pub on_close: Rc<Cell<Option<u64>>>,
    pub on_versionchange: Rc<Cell<Option<u64>>>,
    pub on_abort: Rc<Cell<Option<u64>>>,
    pub on_error: Rc<Cell<Option<u64>>>,
}

unsafe impl Trace for IdbDbData {
    custom_trace!(this, _mark, {});
}

impl Finalize for IdbDbData {}

impl JsData for IdbDbData {}

/// M231: one open connection in the realm registry
/// (`HostState::idb_connections`). Holds only `Rc` clones of
/// the `IdbDbData` cells + the `__veyra_refs` key of the JS
/// object — never a `JsValue` (the module GC rule).
#[derive(Debug, Clone)]
pub(crate) struct IdbConnectionEntry {
    pub conn_id: u64,
    pub name: String,
    pub origin: String,
    pub context: String,
    /// `__idb_db_<conn_id>` — where the JS object lives.
    pub refs_key: String,
    pub closed: Rc<Cell<bool>>,
    pub established: Rc<Cell<bool>>,
    pub listeners: Rc<RefCell<Vec<(String, u64, bool)>>>,
    pub on_close: Rc<Cell<Option<u64>>>,
    pub on_versionchange: Rc<Cell<Option<u64>>>,
    pub on_abort: Rc<Cell<Option<u64>>>,
    pub on_error: Rc<Cell<Option<u64>>>,
}

/// M231: what a blocked request wants to do once the other
/// connections close.
#[derive(Debug, Clone)]
pub(crate) enum IdbPendingKind {
    /// `open(name, version)` needing an upgrade (or queued
    /// behind a pending upgrade/delete of the same database).
    Open { version: Option<u64> },
    /// `deleteDatabase(name)`.
    Delete,
}

/// M231: one upgrade/delete request waiting for other
/// connections of this realm to close
/// (`HostState::idb_pending`, FIFO per database).
#[derive(Debug, Clone)]
pub(crate) struct IdbPendingRequest {
    pub req_id: u64,
    pub name: String,
    pub origin: String,
    pub context: String,
    pub kind: IdbPendingKind,
    /// Versions for the `versionchange` / `blocked` events
    /// (`new_version: None` = delete).
    pub old_version: u64,
    pub new_version: Option<u64>,
    /// `versionchange` already dispatched to the blockers;
    /// `blocked` fires once, right after that dispatch, if
    /// any blocker remains.
    pub notified: bool,
}

/// One `IDBObjectStore` JS object: which store, of which
/// database, under which transaction.
#[derive(Debug, Clone)]
pub(crate) struct IdbStoreData {
    pub db_name: String,
    pub store_name: String,
    pub tx: Rc<RefCell<IdbTxState>>,
}

unsafe impl Trace for IdbStoreData {
    custom_trace!(this, _mark, {});
}

impl Finalize for IdbStoreData {}

impl JsData for IdbStoreData {}

/// One `IDBIndex` JS object.
#[derive(Debug, Clone)]
pub(crate) struct IdbIndexData {
    pub db_name: String,
    pub store_name: String,
    pub index_name: String,
    pub tx: Rc<RefCell<IdbTxState>>,
}

unsafe impl Trace for IdbIndexData {
    custom_trace!(this, _mark, {});
}

impl Finalize for IdbIndexData {}

impl JsData for IdbIndexData {}

/// Mutable state of one `IDBCursor` JS object.
#[derive(Debug)]
pub(crate) struct IdbCursorState {
    pub db_name: String,
    pub store_name: String,
    pub index_name: Option<String>,
    pub direction: String,
    /// (sort key, primary key) snapshot in walk order.
    pub entries: Vec<(IdbKey, IdbKey)>,
    /// Index of the next entry to return.
    pub pos: usize,
    /// The last returned entry, if the cursor is positioned.
    pub current: Option<(IdbKey, IdbKey)>,
    /// True once the cursor walked past the last entry.
    pub exhausted: bool,
    /// The owning request (a `continue()` reuses it).
    pub request: Rc<RefCell<IdbRequestState>>,
    /// `openKeyCursor`: `value` reads `undefined`.
    pub key_only: bool,
    /// The transaction the cursor reads under.
    pub tx: Rc<RefCell<IdbTxState>>,
}

#[derive(Debug)]
pub(crate) struct IdbCursorData {
    pub state: Rc<RefCell<IdbCursorState>>,
}

unsafe impl Trace for IdbCursorData {
    custom_trace!(this, _mark, {});
}

impl Finalize for IdbCursorData {}

impl JsData for IdbCursorData {}

/// One `IDBKeyRange` JS object.
#[derive(Debug, Clone)]
pub(crate) struct IdbRangeData {
    pub range: IdbKeyRange,
}

unsafe impl Trace for IdbRangeData {
    custom_trace!(this, _mark, {});
}

impl Finalize for IdbRangeData {}

impl JsData for IdbRangeData {}

// ---------------------------------------------------------------------------
// `this` downcasts
// ---------------------------------------------------------------------------

fn this_request(this: &BoaValue) -> Result<Rc<RefCell<IdbRequestState>>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-IDBRequest object"));
    };
    let Some(data) = obj.downcast_ref::<IdbRequestData>() else {
        return Err(type_error("method called on a non-IDBRequest object"));
    };
    Ok(data.state.clone())
}

fn this_tx(this: &BoaValue) -> Result<Rc<RefCell<IdbTxState>>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-IDBTransaction object"));
    };
    let Some(data) = obj.downcast_ref::<IdbTxData>() else {
        return Err(type_error("method called on a non-IDBTransaction object"));
    };
    Ok(data.state.clone())
}

fn this_db(this: &BoaValue) -> Result<IdbDbData, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-IDBDatabase object"));
    };
    let Some(data) = obj.downcast_ref::<IdbDbData>() else {
        return Err(type_error("method called on a non-IDBDatabase object"));
    };
    Ok(data.clone())
}

fn this_store(this: &BoaValue) -> Result<IdbStoreData, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-IDBObjectStore object"));
    };
    let Some(data) = obj.downcast_ref::<IdbStoreData>() else {
        return Err(type_error("method called on a non-IDBObjectStore object"));
    };
    Ok(data.clone())
}

fn this_index(this: &BoaValue) -> Result<IdbIndexData, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-IDBIndex object"));
    };
    let Some(data) = obj.downcast_ref::<IdbIndexData>() else {
        return Err(type_error("method called on a non-IDBIndex object"));
    };
    Ok(data.clone())
}

fn this_cursor(this: &BoaValue) -> Result<Rc<RefCell<IdbCursorState>>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-IDBCursor object"));
    };
    let Some(data) = obj.downcast_ref::<IdbCursorData>() else {
        return Err(type_error("method called on a non-IDBCursor object"));
    };
    Ok(data.state.clone())
}

fn this_range(this: &BoaValue) -> Result<IdbKeyRange, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-IDBKeyRange object"));
    };
    let Some(data) = obj.downcast_ref::<IdbRangeData>() else {
        return Err(type_error("method called on a non-IDBKeyRange object"));
    };
    Ok(data.range.clone())
}

// ---------------------------------------------------------------------------
// Listener bookkeeping (callbacks live in `__veyra_refs` as
// `__cb_<id>` — the same discipline as timers / observers)
// ---------------------------------------------------------------------------

/// Store a callback in `__veyra_refs`; returns its id, or
/// `None` when the value is not callable.
fn store_idb_callback(
    state: &Rc<RefCell<HostState>>,
    value: &BoaValue,
    ctx: &mut Context,
) -> Option<u64> {
    let Some(obj) = value.as_object() else {
        return None;
    };
    if JsFunction::from_object(obj).is_none() {
        return None;
    }
    let id = next_ref_id(state);
    store_in_refs(state, &format!("__cb_{id}"), value.clone(), ctx);
    Some(id)
}

/// Read an `on*` handler: the stored callback, or `null`.
fn get_idb_callback(
    state: &Rc<RefCell<HostState>>,
    id: Option<u64>,
    ctx: &mut Context,
) -> BoaValue {
    match id {
        Some(id) => get_from_refs(state, &format!("__cb_{id}"), ctx)
            .unwrap_or_else(|| BoaValue::null()),
        None => BoaValue::null(),
    }
}

/// Set an `on*` handler: callable → stored (replacing the
/// old one), `null` / `undefined` → cleared, anything else →
/// ignored (spec). Returns the id to store.
fn set_idb_callback(
    state: &Rc<RefCell<HostState>>,
    old: Option<u64>,
    value: &BoaValue,
    ctx: &mut Context,
) -> Option<u64> {
    if value.is_null() || value.is_undefined() {
        if let Some(id) = old {
            let refs = refs_object(state);
            let _ = refs.delete_property_or_throw(JsString::from(format!("__cb_{id}")), ctx);
        }
        return None;
    }
    let Some(id) = store_idb_callback(state, value, ctx) else {
        return old;
    };
    if let Some(old_id) = old {
        let refs = refs_object(state);
        let _ = refs.delete_property_or_throw(JsString::from(format!("__cb_{old_id}")), ctx);
    }
    Some(id)
}

/// `addEventListener(type, listener, options?)` shared by
/// requests and transactions. A non-callable listener is a
/// no-op (spec). `options` may be a boolean (capture,
/// ignored — IDB events do not bubble) or an object with
/// `once`.
fn idb_add_event_listener(
    listeners: &mut Vec<(String, u64, bool)>,
    state: &Rc<RefCell<HostState>>,
    args: &[BoaValue],
    ctx: &mut Context,
) {
    let Ok(event_type) = arg_string(args, 0, ctx) else {
        return;
    };
    let Some(listener) = args.get(1) else {
        return;
    };
    let Some(id) = store_idb_callback(state, listener, ctx) else {
        return;
    };
    let mut once = false;
    if let Some(options) = args.get(2).and_then(|v| v.as_object()) {
        if let Ok(v) = options.get(JsString::from("once"), ctx) {
            once = v.as_boolean().unwrap_or(false);
        }
    }
    listeners.push((event_type, id, once));
}

/// `removeEventListener(type, listener)`: removes entries
/// whose stored callback IS the passed object (identity via
/// `JsObject` pointer equality).
fn idb_remove_event_listener(
    listeners: &mut Vec<(String, u64, bool)>,
    state: &Rc<RefCell<HostState>>,
    args: &[BoaValue],
    ctx: &mut Context,
) {
    let Ok(event_type) = arg_string(args, 0, ctx) else {
        return;
    };
    let Some(listener_obj) = args.get(1).and_then(|v| v.as_object()) else {
        return;
    };
    let mut removed: Vec<u64> = Vec::new();
    listeners.retain(|(t, id, _)| {
        if *t != event_type {
            return true;
        }
        let same = get_from_refs(state, &format!("__cb_{id}"), ctx)
            .and_then(|v| v.as_object())
            .map(|o| o == listener_obj)
            .unwrap_or(false);
        if same {
            removed.push(*id);
            false
        } else {
            true
        }
    });
    let refs = refs_object(state);
    for id in removed {
        let _ = refs.delete_property_or_throw(JsString::from(format!("__cb_{id}")), ctx);
    }
}

/// Call the `on*` handler + the `addEventListener` listeners
/// for one event on a request or transaction. `target` is the
/// `this` the listeners run with; `event_obj` is a real
/// `Event` object (built by the caller, with own `target` /
/// `currentTarget` data properties — an own data property
/// shadows the prototype's getter-only accessor). Throwing
/// listeners are recorded as script errors and never stop
/// the remaining listeners (M23 precedent). Returns the ref
/// ids of `once` listeners that ran, so the caller can
/// remove them from the list AFTER the dispatch (the list is
/// snapshotted before invoking — a listener added during a
/// dispatch does not run in that dispatch, `events.rs`
/// pattern).
fn dispatch_idb_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    target: &BoaValue,
    event_obj: &JsObject,
    on_handler: Option<u64>,
    listeners: &[(String, u64, bool)],
    event_type: &str,
    event_state: &Rc<RefCell<EventState>>,
) -> Vec<u64> {
    dispatch_idb_event_phase(
        ctx, state, target, event_obj, on_handler, listeners, event_type, event_state, 2,
    )
}

/// M231: one dispatch phase at an explicit `eventPhase`
/// (2 = AT_TARGET, 3 = BUBBLING for the transaction /
/// database phases of a bubbling `error` / `abort`).
#[allow(clippy::too_many_arguments)]
fn dispatch_idb_event_phase(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    target: &BoaValue,
    event_obj: &JsObject,
    on_handler: Option<u64>,
    listeners: &[(String, u64, bool)],
    event_type: &str,
    event_state: &Rc<RefCell<EventState>>,
    phase: u8,
) -> Vec<u64> {
    event_state.borrow_mut().begin_target_dispatch();
    event_state.borrow_mut().event_phase = phase;
    if let Some(id) = on_handler {
        if let Err((err, thrown)) =
            call_stored_callback_thrown(ctx, state, id, target, &[BoaValue::from(event_obj.clone())])
        {
            crate::events::record_and_report_callback_error(ctx, state, err, thrown);
        }
    }
    let mut once_fired: Vec<u64> = Vec::new();
    for (t, id, once) in listeners {
        if *t != event_type {
            continue;
        }
        if event_state.borrow().immediate_propagation_stopped {
            break;
        }
        if let Err((err, thrown)) =
            call_stored_callback_thrown(ctx, state, *id, target, &[BoaValue::from(event_obj.clone())])
        {
            crate::events::record_and_report_callback_error(ctx, state, err, thrown);
        }
        if *once {
            once_fired.push(*id);
        }
    }
    event_state.borrow_mut().end_target_dispatch();
    once_fired
}

/// Remove `once` listeners (by ref id) from a list and drop
/// their `__veyra_refs` entries.
fn drop_once_listeners(
    state: &Rc<RefCell<HostState>>,
    listeners: &mut Vec<(String, u64, bool)>,
    once_fired: &[u64],
    ctx: &mut Context,
) {
    if once_fired.is_empty() {
        return;
    }
    listeners.retain(|(_, id, _)| !once_fired.contains(id));
    let refs = refs_object(state);
    for id in once_fired {
        let _ = refs.delete_property_or_throw(JsString::from(format!("__cb_{id}")), ctx);
    }
}

/// M231: dispatch one event at one database connection
/// (its `on*` handler + listeners), with `currentTarget`
/// set to the connection for the dispatch and restored to
/// `restore_current` after (the bubble phases keep the
/// original `target`). Returns false when the JS object is
/// gone from refs (nothing dispatched).
fn dispatch_db_connection_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    entry: &IdbConnectionEntry,
    event_obj: &JsObject,
    event_state: &Rc<RefCell<EventState>>,
    event_type: &str,
    phase: u8,
    restore_current: &BoaValue,
) -> bool {
    let Some(db_obj) = get_from_refs(state, &entry.refs_key, ctx).and_then(|v| v.as_object())
    else {
        return false;
    };
    let on_handler = match event_type {
        "close" => entry.on_close.get(),
        "versionchange" => entry.on_versionchange.get(),
        "abort" => entry.on_abort.get(),
        "error" => entry.on_error.get(),
        _ => None,
    };
    let listeners = entry.listeners.borrow().clone();
    let target = BoaValue::from(db_obj);
    let _ = define_data(event_obj, "currentTarget", target.clone(), true, true, true, ctx);
    let once_fired = dispatch_idb_event_phase(
        ctx,
        state,
        &target,
        event_obj,
        on_handler,
        &listeners,
        event_type,
        event_state,
        phase,
    );
    drop_once_listeners(state, &mut entry.listeners.borrow_mut(), &once_fired, ctx);
    let _ = define_data(
        event_obj,
        "currentTarget",
        restore_current.clone(),
        true,
        true,
        true,
        ctx,
    );
    true
}

/// M231: the registry entry for one connection id.
fn connection_entry(
    state: &Rc<RefCell<HostState>>,
    conn_id: u64,
) -> Option<IdbConnectionEntry> {
    state
        .borrow()
        .idb_connections
        .iter()
        .find(|e| e.conn_id == conn_id)
        .cloned()
}

/// M231: established, still-open connections to one database
/// in this realm, excluding `exclude_conn` (the requester's
/// own not-yet-established connection never blocks itself).
fn blocking_connections(
    state: &Rc<RefCell<HostState>>,
    context: &str,
    origin: &str,
    name: &str,
    exclude_conn: u64,
) -> Vec<IdbConnectionEntry> {
    state
        .borrow()
        .idb_connections
        .iter()
        .filter(|e| {
            e.context == context
                && e.origin == origin
                && e.name == name
                && e.conn_id != exclude_conn
                && e.established.get()
                && !e.closed.get()
        })
        .cloned()
        .collect()
}

/// Build a real `Event` object for an IDB dispatch, with own
/// `target` / `currentTarget` data properties (via
/// `define_property_or_throw`, NOT `set` — the prototype's
/// `target` accessor is getter-only, so `set` would be a
/// silent no-op) and optional extra own properties.
fn idb_event_object(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_type: &str,
    target: &BoaValue,
    extra: &[(&str, BoaValue)],
) -> (JsObject, Rc<RefCell<EventState>>) {
    // M231: IDB event flags — `error` bubbles + cancelable,
    // `abort` bubbles; everything else neither.
    let (bubbles, cancelable) = match event_type {
        "error" => (true, true),
        "abort" => (true, false),
        _ => (false, false),
    };
    let event_state = Rc::new(RefCell::new(EventState::new(
        event_type.to_string(),
        bubbles,
        cancelable,
        false,
    )));
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.is_trusted = true;
        borrowed.composed_path_target = Some(target.clone());
    }
    // M242: versionchange + upgradeneeded events are
    // IDBVersionChangeEvent instances (spec); blocked and
    // the rest stay plain Event.
    let event_obj = if matches!(event_type, "versionchange" | "upgradeneeded") {
        match get_from_refs(state, "__idb_version_change_proto", ctx)
            .and_then(|v| v.as_object())
        {
            Some(proto) => {
                let obj = wrap_event_with_proto(event_state.clone(), &proto, ctx);
                for (name, value) in extra {
                    let _ = define_data(
                        &obj,
                        &format!("__{name}"),
                        value.clone(),
                        true,
                        false,
                        true,
                        ctx,
                    );
                }
                obj
            }
            None => wrap_event(event_state.clone(), ctx, state),
        }
    } else {
        wrap_event(event_state.clone(), ctx, state)
    };
    let _ = define_data(&event_obj, "target", target.clone(), true, true, true, ctx);
    let _ = define_data(
        &event_obj,
        "currentTarget",
        target.clone(),
        true,
        true,
        true,
        ctx,
    );
    for (name, value) in extra {
        let _ = define_data(&event_obj, name, value.clone(), true, true, true, ctx);
    }
    (event_obj, event_state)
}

// ---------------------------------------------------------------------------
// Object construction (prototypes live in `__veyra_refs`)
// ---------------------------------------------------------------------------

fn idb_proto(
    state: &Rc<RefCell<HostState>>,
    key: &str,
    ctx: &mut Context,
) -> Result<JsObject, BoaError> {
    get_from_refs(state, key, ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error(format!("IndexedDB prototype {key} not installed")))
}

/// Build a fresh `IDBRequest` object + its state, stored in
/// `__veyra_refs` under `__idb_req_<id>` (so the completion
/// job can find it even when the page dropped its reference).
fn new_idb_request(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    result: IdbRequestResult,
    error: Option<(String, String)>,
    tx: Option<Rc<RefCell<IdbTxState>>>,
    upgrade: Option<(u64, u64, Rc<RefCell<IdbTxState>>)>,
    cursor_held: bool,
    source_key: Option<String>,
    open_request: bool,
) -> Result<(JsObject, Rc<RefCell<IdbRequestState>>), BoaError> {
    let id = next_ref_id(state);
    let req_state = Rc::new(RefCell::new(IdbRequestState {
        id,
        done: false,
        result,
        error,
        listeners: Vec::new(),
        on_success: None,
        on_error: None,
        on_upgrade: None,
        on_blocked: None,
        tx,
        upgrade,
        upgrade_active: false,
        cursor_held,
        source_key,
    }));
    // M242: open/delete requests are IDBOpenDBRequest.
    let proto = idb_proto(
        state,
        if open_request {
            "__idb_open_request_proto"
        } else {
            "__idb_request_proto"
        },
        ctx,
    )?;
    let obj = ObjectInitializer::with_native_data_and_proto(
        IdbRequestData {
            state: req_state.clone(),
        },
        proto,
        ctx,
    )
    .build();
    store_in_refs(state, &format!("__idb_req_{id}"), BoaValue::from(obj.clone()), ctx);
    Ok((obj, req_state))
}

fn new_idb_db_object(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &str,
    conn_id: u64,
) -> Result<JsObject, BoaError> {
    let proto = idb_proto(state, "__idb_db_proto", ctx)?;
    let obj = ObjectInitializer::with_native_data_and_proto(
        IdbDbData {
            name: name.to_string(),
            conn_id,
            closed: Rc::new(Cell::new(false)),
            established: Rc::new(Cell::new(false)),
            listeners: Rc::new(RefCell::new(Vec::new())),
            on_close: Rc::new(Cell::new(None)),
            on_versionchange: Rc::new(Cell::new(None)),
            on_abort: Rc::new(Cell::new(None)),
            on_error: Rc::new(Cell::new(None)),
        },
        proto,
        ctx,
    )
    .build();
    Ok(obj)
}

fn new_idb_tx_object(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    tx_state: Rc<RefCell<IdbTxState>>,
) -> Result<JsObject, BoaError> {
    let proto = idb_proto(state, "__idb_tx_proto", ctx)?;
    let obj = ObjectInitializer::with_native_data_and_proto(
        IdbTxData {
            state: tx_state.clone(),
        },
        proto,
        ctx,
    )
    .build();
    let id = tx_state.borrow().id;
    store_in_refs(state, &format!("__idb_tx_{id}"), BoaValue::from(obj.clone()), ctx);
    Ok(obj)
}

fn new_idb_store_object(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    db_name: &str,
    store_name: &str,
    tx: Rc<RefCell<IdbTxState>>,
) -> Result<JsObject, BoaError> {
    let proto = idb_proto(state, "__idb_store_proto", ctx)?;
    let obj = ObjectInitializer::with_native_data_and_proto(
        IdbStoreData {
            db_name: db_name.to_string(),
            store_name: store_name.to_string(),
            tx,
        },
        proto,
        ctx,
    )
    .build();
    Ok(obj)
}

fn new_idb_index_object(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    db_name: &str,
    store_name: &str,
    index_name: &str,
    tx: Rc<RefCell<IdbTxState>>,
) -> Result<JsObject, BoaError> {
    let proto = idb_proto(state, "__idb_index_proto", ctx)?;
    let obj = ObjectInitializer::with_native_data_and_proto(
        IdbIndexData {
            db_name: db_name.to_string(),
            store_name: store_name.to_string(),
            index_name: index_name.to_string(),
            tx,
        },
        proto,
        ctx,
    )
    .build();
    Ok(obj)
}

fn new_idb_cursor_object(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    cursor_state: Rc<RefCell<IdbCursorState>>,
) -> Result<JsObject, BoaError> {
    // M242: openCursor → IDBCursorWithValue, openKeyCursor
    // → IDBCursor.
    let proto = idb_proto(
        state,
        if cursor_state.borrow().key_only {
            "__idb_cursor_proto"
        } else {
            "__idb_cursor_with_value_proto"
        },
        ctx,
    )?;
    let obj = ObjectInitializer::with_native_data_and_proto(
        IdbCursorData {
            state: cursor_state,
        },
        proto,
        ctx,
    )
    .build();
    Ok(obj)
}

fn new_idb_range_object(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    range: IdbKeyRange,
) -> Result<JsObject, BoaError> {
    let proto = idb_proto(state, "__idb_keyrange_proto", ctx)?;
    let obj =
        ObjectInitializer::with_native_data_and_proto(IdbRangeData { range }, proto, ctx).build();
    Ok(obj)
}

/// A JS array of strings (fresh each access — the driver
/// spreads `objectStoreNames` / `indexNames` and passes them
/// to `transaction()`, so they must be real arrays).
fn string_array(names: &[String], ctx: &mut Context) -> BoaValue {
    BoaValue::from(JsArray::from_iter(names.iter().map(|n| js_str(n)), ctx))
}

// ---------------------------------------------------------------------------
// Completion scheduling (GenericJob — the M23 pattern)
// ---------------------------------------------------------------------------

/// Enqueue the completion job for one request. The job never
/// returns `Err`: a throwing listener is recorded as a script
/// error, and `run_jobs` would otherwise bail and starve
/// later jobs.
fn schedule_idb_completion(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    req_id: u64,
) {
    let state2 = state.clone();
    let realm = ctx.realm().clone();
    ctx.enqueue_job(
        GenericJob::new(
            move |ctx: &mut Context| {
                complete_idb_request(ctx, &state2, req_id);
                state2.borrow_mut().host_jobs_run += 1;
                Ok(BoaValue::undefined())
            },
            realm,
        )
        .into(),
    );
}

/// Enqueue the `complete` job for one transaction.
/// Schedule the `complete` job for one transaction, at the
/// given hop: hop 0 defers once more (see `complete_idb_tx`),
/// hop 1 is the committing job.
fn schedule_idb_tx_complete(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    tx_id: u64,
    hop: u8,
) {
    let state2 = state.clone();
    let realm = ctx.realm().clone();
    ctx.enqueue_job(
        GenericJob::new(
            move |ctx: &mut Context| {
                complete_idb_tx(ctx, &state2, tx_id, "complete", hop);
                state2.borrow_mut().host_jobs_run += 1;
                Ok(BoaValue::undefined())
            },
            realm,
        )
        .into(),
    );
}

/// Enqueue the abort jobs for one transaction. Manual
/// `tx.abort()` fires `error` + `abort` (the pinned M51
/// deviation); a request error already bubbled its `error`
/// through the transaction, so only `abort` follows.
fn schedule_idb_tx_abort(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    tx_id: u64,
    with_error: bool,
) {
    let state2 = state.clone();
    let realm = ctx.realm().clone();
    ctx.enqueue_job(
        GenericJob::new(
            move |ctx: &mut Context| {
                if with_error {
                    complete_idb_tx(ctx, &state2, tx_id, "error", 0);
                }
                complete_idb_tx(ctx, &state2, tx_id, "abort", 0);
                state2.borrow_mut().host_jobs_run += 1;
                Ok(BoaValue::undefined())
            },
            realm,
        )
        .into(),
    );
}

/// Dispatch one transaction event (`complete`, `error` or
/// `abort`) on its object. A missing object (page dropped it
/// and the refs entry was never stored — impossible through
/// `new_idb_tx_object`) is a silent no-op. A `complete`
/// dispatch re-checks the pending count first: the complete
/// job is queued when the count hits zero, but a promise
/// continuation (which runs before generic jobs in Boa's
/// executor) may have placed a new request since — in Chrome
/// the transaction commits at the next *task*, not at request
/// completion, so `await req(add)` followed by another `add`
/// on the same transaction must keep working.
///
/// The hop count is the second half of that: Boa drains
/// promise jobs in snapshot batches, so a `Promise.all`
/// continuation that follows the last request's success runs
/// a full executor iteration AFTER the first commit job. A
/// hop-0 job therefore never commits — it schedules a hop-1
/// job and returns, giving that continuation one iteration
/// to place a request (or touch the transaction) first; the
/// hop-1 job commits, still inside the same `run_jobs` drain.
/// (`error`/`abort` are never deferred: an abort is
/// immediate.)
fn complete_idb_tx(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    tx_id: u64,
    event_type: &str,
    hop: u8,
) {
    let Some(tx_obj) = get_from_refs(state, &format!("__idb_tx_{tx_id}"), ctx)
        .and_then(|v| v.as_object())
    else {
        return;
    };
    // Extract the state first — `downcast_ref` borrows
    // `tx_obj`, and `target` moves it below.
    let tx_state = {
        let Some(data) = tx_obj.downcast_ref::<IdbTxData>() else {
            return;
        };
        data.state.clone()
    };
    if event_type == "complete" {
        let mut borrowed = tx_state.borrow_mut();
        if borrowed.pending != 0 || !borrowed.active {
            // New requests arrived after the complete job was
            // queued, or the transaction already aborted — the
            // transaction lives on (its new requests will
            // schedule a fresh complete job).
            return;
        }
        if hop == 0 {
            // Defer one executor iteration: the promise
            // continuation after the last request's success
            // has not run yet (see above).
            drop(borrowed);
            schedule_idb_tx_complete(ctx, state, tx_id, 1);
            return;
        }
        borrowed.active = false;
    }
    let (on_handler, listeners) = {
        let borrowed = tx_state.borrow();
        let on = match event_type {
            "complete" => borrowed.on_complete,
            "error" => borrowed.on_error,
            "abort" => borrowed.on_abort,
            _ => None,
        };
        (on, borrowed.listeners.clone())
    };
    let target = BoaValue::from(tx_obj);
    let (event_obj, event_state) = idb_event_object(ctx, state, event_type, &target, &[]);
    let once_fired = dispatch_idb_event(
        ctx,
        state,
        &target,
        &event_obj,
        on_handler,
        &listeners,
        event_type,
        &event_state,
    );
    drop_once_listeners(state, &mut tx_state.borrow_mut().listeners, &once_fired, ctx);
    // M231: `error` / `abort` bubble to the database.
    if event_type == "error" || event_type == "abort" {
        bubble_idb_event_to_db(
            ctx,
            state,
            &tx_state,
            &target,
            &event_obj,
            &event_state,
            event_type,
        );
    }
}

/// The request completion job: mark the request done, then
/// dispatch `upgradeneeded` (if any) + `success`, or `error`.
/// After a successful dispatch, drive the owning
/// transaction's pending count — when it reaches zero the
/// transaction completes (via its own chained job, so
/// `complete` fires strictly after the last `success`).
fn complete_idb_request(ctx: &mut Context, state: &Rc<RefCell<HostState>>, req_id: u64) {
    let Some(req_obj) = get_from_refs(state, &format!("__idb_req_{req_id}"), ctx)
        .and_then(|v| v.as_object())
    else {
        return;
    };
    let Some(data) = req_obj.downcast_ref::<IdbRequestData>() else {
        return;
    };
    let req_state = data.state.clone();
    {
        let mut borrowed = req_state.borrow_mut();
        if borrowed.done {
            return;
        }
        borrowed.done = true;
    }
    // Snapshot everything the dispatch needs — listeners run
    // JS, which may call back into these bindings.
    let (error, upgrade, tx) = {
        let borrowed = req_state.borrow();
        (borrowed.error.clone(), borrowed.upgrade.clone(), borrowed.tx.clone())
    };
    let target = BoaValue::from(req_obj.clone());
    if let Some((name, message)) = error {
        let (on_handler, listeners) = {
            let borrowed = req_state.borrow();
            (borrowed.on_error, borrowed.listeners.clone())
        };
        let (event_obj, event_state) = idb_event_object(ctx, state, "error", &target, &[]);
        let once_fired = dispatch_idb_event(
            ctx,
            state,
            &target,
            &event_obj,
            on_handler,
            &listeners,
            "error",
            &event_state,
        );
        drop_once_listeners(state, &mut req_state.borrow_mut().listeners, &once_fired, ctx);
        // M231: the error bubbles request -> transaction ->
        // database (same event object, `target` stays the
        // request). `preventDefault()` at any phase keeps
        // the transaction alive; otherwise it aborts.
        if let Some(tx_state) = tx {
            let tx_id = tx_state.borrow().id;
            if !event_state.borrow().propagation_stopped {
                if let Some(tx_obj) =
                    get_from_refs(state, &format!("__idb_tx_{tx_id}"), ctx)
                        .and_then(|v| v.as_object())
                {
                    let (tx_on, tx_listeners) = {
                        let borrowed = tx_state.borrow();
                        (borrowed.on_error, borrowed.listeners.clone())
                    };
                    let tx_target = BoaValue::from(tx_obj);
                    let _ = define_data(
                        &event_obj,
                        "currentTarget",
                        tx_target.clone(),
                        true,
                        true,
                        true,
                        ctx,
                    );
                    let once = dispatch_idb_event_phase(
                        ctx,
                        state,
                        &tx_target,
                        &event_obj,
                        tx_on,
                        &tx_listeners,
                        "error",
                        &event_state,
                        3,
                    );
                    drop_once_listeners(
                        state,
                        &mut tx_state.borrow_mut().listeners,
                        &once,
                        ctx,
                    );
                    bubble_idb_event_to_db(
                        ctx,
                        state,
                        &tx_state,
                        &target,
                        &event_obj,
                        &event_state,
                        "error",
                    );
                    let _ = define_data(
                        &event_obj,
                        "currentTarget",
                        target.clone(),
                        true,
                        true,
                        true,
                        ctx,
                    );
                }
            }
            let canceled = event_state.borrow().default_prevented;
            let (pending, active) = {
                let mut borrowed = tx_state.borrow_mut();
                if borrowed.pending > 0 {
                    borrowed.pending -= 1;
                }
                if !canceled && borrowed.active {
                    borrowed.active = false;
                    if borrowed.error.is_none() {
                        borrowed.error = Some((name, message));
                    }
                }
                (borrowed.pending, borrowed.active)
            };
            if canceled {
                if pending == 0 && active {
                    schedule_idb_tx_complete(ctx, state, tx_id, 0);
                }
            } else {
                schedule_idb_tx_abort(ctx, state, tx_id, false);
            }
        } else if let Some(entry) = connection_entry(state, req_id) {
            // A failed open never establishes its connection.
            entry.closed.set(true);
            state
                .borrow_mut()
                .idb_connections
                .retain(|e| e.conn_id != req_id);
        }
        return;
    }
    if let Some((old_version, new_version, upgrade_tx)) = upgrade {
        // `upgradeneeded` first, with `request.result` already
        // the database and `request.transaction` the
        // versionchange transaction (the driver reads both
        // inside its listener).
        req_state.borrow_mut().upgrade_active = true;
        let (on_handler, listeners) = {
            let borrowed = req_state.borrow();
            (borrowed.on_upgrade, borrowed.listeners.clone())
        };
        let (event_obj, event_state) = idb_event_object(
            ctx,
            state,
            "upgradeneeded",
            &target,
            &[
                ("oldVersion", BoaValue::from(old_version as f64)),
                ("newVersion", BoaValue::from(new_version as f64)),
            ],
        );
        let once_fired = dispatch_idb_event(
            ctx,
            state,
            &target,
            &event_obj,
            on_handler,
            &listeners,
            "upgradeneeded",
            &event_state,
        );
        drop_once_listeners(state, &mut req_state.borrow_mut().listeners, &once_fired, ctx);
        req_state.borrow_mut().upgrade_active = false;
        // The upgrade window closes: `createObjectStore` /
        // `createIndex` / `deleteIndex` outside it throw.
        let db_name = upgrade_tx.borrow().db_name.clone();
        let refs = refs_object(state);
        let _ = refs.delete_property_or_throw(
            JsString::from(format!("__idb_upgrade_{db_name}")),
            ctx,
        );
        // The versionchange transaction commits once its
        // pending requests drain; with none pending it
        // completes right after this `success`. The
        // deactivation happens in the complete job itself
        // (see `complete_idb_tx`) — a promise continuation
        // may still place a request first.
        let upgrade_tx_id = upgrade_tx.borrow().id;
        let upgrade_pending = upgrade_tx.borrow().pending;
        let upgrade_active = upgrade_tx.borrow().active;
        if upgrade_pending == 0 && upgrade_active {
            schedule_idb_tx_complete(ctx, state, upgrade_tx_id, 0);
        }
    }
    // M231: a successful open establishes its connection
    // (it can now receive `versionchange` and block later
    // upgrades/deletes).
    if matches!(req_state.borrow().result, IdbRequestResult::Db) {
        if let Some(entry) = connection_entry(state, req_id) {
            entry.established.set(true);
        }
    }
    {
        let (on_handler, listeners) = {
            let borrowed = req_state.borrow();
            (borrowed.on_success, borrowed.listeners.clone())
        };
        let (event_obj, event_state) = idb_event_object(ctx, state, "success", &target, &[]);
        let once_fired = dispatch_idb_event(
            ctx,
            state,
            &target,
            &event_obj,
            on_handler,
            &listeners,
            "success",
            &event_state,
        );
        drop_once_listeners(state, &mut req_state.borrow_mut().listeners, &once_fired, ctx);
    }
    // Drive the owning transaction's pending count. A cursor
    // request holds its count until it is exhausted (result
    // `Null`), so the transaction stays alive across
    // `continue()` calls.
    if let Some(tx_state) = tx {
        let (cursor_held, result_is_null) = {
            let borrowed = req_state.borrow();
            (
                borrowed.cursor_held,
                matches!(borrowed.result, IdbRequestResult::Null),
            )
        };
        let (tx_id, pending, active, errored) = {
            let mut borrowed = tx_state.borrow_mut();
            if (!cursor_held || result_is_null) && borrowed.pending > 0 {
                borrowed.pending -= 1;
            }
            (
                borrowed.id,
                borrowed.pending,
                borrowed.active,
                borrowed.error.is_some(),
            )
        };
        if pending == 0 && active && !errored {
            // Do NOT deactivate here: the complete job
            // re-checks the count when it runs (a promise
            // continuation may place a new request first).
            schedule_idb_tx_complete(ctx, state, tx_id, 0);
        }
    }
}

// ---------------------------------------------------------------------------
// M231 lifecycle: connection registry, blocked upgrades/deletes
// ---------------------------------------------------------------------------

/// Enqueue the lifecycle job: dispatch `versionchange` to
/// blockers, `blocked` to a still-blocked request, and apply
/// every pending request whose blockers have closed. Runs as
/// a job (a task), never synchronously inside `open()` /
/// `deleteDatabase()` / `close()`.
fn schedule_idb_lifecycle(ctx: &mut Context, state: &Rc<RefCell<HostState>>) {
    let state2 = state.clone();
    let realm = ctx.realm().clone();
    ctx.enqueue_job(
        GenericJob::new(
            move |ctx: &mut Context| {
                process_idb_pending(ctx, &state2);
                state2.borrow_mut().host_jobs_run += 1;
                Ok(BoaValue::undefined())
            },
            realm,
        )
        .into(),
    );
}

/// Apply one open request's outcome against the store
/// (version bump / creation / error) and schedule its
/// completion. The request + database objects already exist
/// (created by `idb_open`, possibly long before a blocked
/// upgrade unblocks); the version is bumped NOW, before
/// `upgradeneeded` runs — no rollback on a throwing
/// listener (the M51 documented shape).
fn apply_idb_open(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    req_id: u64,
    name: &str,
    origin: &IdbOrigin,
    version: Option<u64>,
) {
    let (needs_upgrade, old_version, new_version, open_error) = {
        let mut maps = origin.maps.borrow_mut();
        match maps.get_db_mut(&origin.context, &origin.origin, name) {
            Some(db) => {
                let cur = db.version;
                match version {
                    None => (false, cur, cur, None),
                    Some(v) if v > cur => {
                        db.version = v;
                        (true, cur, v, None)
                    }
                    Some(v) if v == cur => (false, cur, cur, None),
                    Some(v) => (
                        false,
                        cur,
                        cur,
                        Some((
                            "VersionError".to_string(),
                            format!(
                                "The requested version ({v}) is less than the existing version ({cur})"
                            ),
                        )),
                    ),
                }
            }
            None => {
                if maps.databases(&origin.context, &origin.origin).len()
                    >= MAX_IDB_DATABASES_PER_ORIGIN
                {
                    (
                        false,
                        0,
                        0,
                        Some((
                            "QuotaExceededError".to_string(),
                            "Too many IndexedDB databases for this origin".to_string(),
                        )),
                    )
                } else {
                    let v = version.unwrap_or(1);
                    let db = maps.open_db(&origin.context, &origin.origin, name);
                    db.version = v;
                    (true, 0, v, None)
                }
            }
        }
    };
    let req_state = {
        let Some(req_obj) = get_from_refs(state, &format!("__idb_req_{req_id}"), ctx)
            .and_then(|v| v.as_object())
        else {
            return;
        };
        let Some(data) = req_obj.downcast_ref::<IdbRequestData>() else {
            return;
        };
        data.state.clone()
    };
    if let Some(error) = open_error {
        let mut borrowed = req_state.borrow_mut();
        borrowed.result = IdbRequestResult::Undefined;
        borrowed.error = Some(error);
        drop(borrowed);
        schedule_idb_completion(ctx, state, req_id);
        return;
    }
    if needs_upgrade {
        let tx_state = Rc::new(RefCell::new(IdbTxState {
            id: next_ref_id(state),
            db_name: name.to_string(),
            store_names: Vec::new(),
            mode: "versionchange".to_string(),
            versionchange: true,
            pending: 0,
            active: true,
            error: None,
            listeners: Vec::new(),
            on_complete: None,
            on_error: None,
            on_abort: None,
            db_key: format!("__idb_db_{req_id}"),
        }));
        let Ok(tx_obj) = new_idb_tx_object(ctx, state, tx_state.clone()) else {
            return;
        };
        store_in_refs(
            state,
            &format!("__idb_upgrade_{name}"),
            BoaValue::from(tx_obj),
            ctx,
        );
        req_state.borrow_mut().upgrade = Some((old_version, new_version, tx_state));
    }
    schedule_idb_completion(ctx, state, req_id);
}

/// Apply one delete request: remove the database and
/// schedule the request's `success`.
fn apply_idb_delete(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    req_id: u64,
    name: &str,
    origin: &IdbOrigin,
) {
    origin
        .maps
        .borrow_mut()
        .delete_db(&origin.context, &origin.origin, name);
    schedule_idb_completion(ctx, state, req_id);
}

/// Fire `versionchange` (old/new versions; `new` is `null`
/// for a delete) at every blocking connection.
fn dispatch_versionchange(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    pending: &IdbPendingRequest,
    blockers: &[IdbConnectionEntry],
) {
    let new_value = match pending.new_version {
        Some(v) => BoaValue::from(v as f64),
        None => BoaValue::null(),
    };
    for entry in blockers {
        let Some(db_obj) =
            get_from_refs(state, &entry.refs_key, ctx).and_then(|v| v.as_object())
        else {
            continue;
        };
        let target = BoaValue::from(db_obj);
        let (event_obj, event_state) = idb_event_object(
            ctx,
            state,
            "versionchange",
            &target,
            &[
                ("oldVersion", BoaValue::from(pending.old_version as f64)),
                ("newVersion", new_value.clone()),
            ],
        );
        dispatch_db_connection_event(
            ctx,
            state,
            entry,
            &event_obj,
            &event_state,
            "versionchange",
            2,
            &target,
        );
    }
}

/// Fire `blocked` at the waiting request (once, after the
/// `versionchange` dispatch left a blocker open).
fn dispatch_blocked(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    pending: &IdbPendingRequest,
) {
    let Some(req_obj) = get_from_refs(state, &format!("__idb_req_{}", pending.req_id), ctx)
        .and_then(|v| v.as_object())
    else {
        return;
    };
    let req_state = {
        let Some(data) = req_obj.downcast_ref::<IdbRequestData>() else {
            return;
        };
        data.state.clone()
    };
    let (on_handler, listeners) = {
        let borrowed = req_state.borrow();
        (borrowed.on_blocked, borrowed.listeners.clone())
    };
    let new_value = match pending.new_version {
        Some(v) => BoaValue::from(v as f64),
        None => BoaValue::null(),
    };
    let target = BoaValue::from(req_obj);
    let (event_obj, event_state) = idb_event_object(
        ctx,
        state,
        "blocked",
        &target,
        &[
            ("oldVersion", BoaValue::from(pending.old_version as f64)),
            ("newVersion", new_value),
        ],
    );
    let once_fired = dispatch_idb_event(
        ctx,
        state,
        &target,
        &event_obj,
        on_handler,
        &listeners,
        "blocked",
        &event_state,
    );
    drop_once_listeners(state, &mut req_state.borrow_mut().listeners, &once_fired, ctx);
}

/// Drive the pending queue: FIFO per database. A head
/// request with blockers gets its `versionchange` dispatch
/// (once) and `blocked` if a blocker remains; a head
/// request without blockers applies immediately. Other
/// databases' requests are not held up by a blocked head.
fn process_idb_pending(ctx: &mut Context, state: &Rc<RefCell<HostState>>) {
    loop {
        // Prune closed connections from the registry.
        state
            .borrow_mut()
            .idb_connections
            .retain(|e| !e.closed.get());
        let pendings = state.borrow().idb_pending.clone();
        if pendings.is_empty() {
            return;
        }
        let mut progressed = false;
        for (index, pending) in pendings.iter().enumerate() {
            // FIFO per database: an earlier pending request
            // for the same database goes first.
            if pendings[..index].iter().any(|p| {
                p.context == pending.context
                    && p.origin == pending.origin
                    && p.name == pending.name
            }) {
                continue;
            }
            let blockers = blocking_connections(
                state,
                &pending.context,
                &pending.origin,
                &pending.name,
                pending.req_id,
            );
            if blockers.is_empty() {
                state
                    .borrow_mut()
                    .idb_pending
                    .retain(|p| p.req_id != pending.req_id);
                let hook = {
                    let borrowed = state.borrow();
                    let shared = borrowed.shared.borrow();
                    shared.idb_hook.clone()
                };
                let Some(hook) = hook else {
                    return;
                };
                let mut origin = hook(&pending.origin);
                origin.context = pending.context.clone();
                origin.origin = pending.origin.clone();
                match &pending.kind {
                    IdbPendingKind::Open { version } => {
                        apply_idb_open(ctx, state, pending.req_id, &pending.name, &origin, *version)
                    }
                    IdbPendingKind::Delete => {
                        apply_idb_delete(ctx, state, pending.req_id, &pending.name, &origin)
                    }
                }
                progressed = true;
                break;
            }
            if !pending.notified {
                if let Some(p) = state
                    .borrow_mut()
                    .idb_pending
                    .iter_mut()
                    .find(|p| p.req_id == pending.req_id)
                {
                    p.notified = true;
                }
                dispatch_versionchange(ctx, state, pending, &blockers);
                // Handlers may have closed every blocker —
                // loop to apply; otherwise `blocked` fires.
                let remaining = blocking_connections(
                    state,
                    &pending.context,
                    &pending.origin,
                    &pending.name,
                    pending.req_id,
                );
                if remaining.is_empty() {
                    progressed = true;
                    break;
                }
                dispatch_blocked(ctx, state, pending);
            }
        }
        if !progressed {
            return;
        }
    }
}

/// M231: abnormal-close detection, called from the tick
/// pump. An established connection whose database vanished
/// from the store (deleted from another realm/tab, or the
/// context's data cleared) is force-closed: mark it closed
/// and fire the `close` event. `close()` itself never fires
/// it (spec). Returns whether any event fired.
pub(crate) fn check_idb_forced_close(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> bool {
    let entries: Vec<IdbConnectionEntry> = state
        .borrow()
        .idb_connections
        .iter()
        .filter(|e| e.established.get() && !e.closed.get())
        .cloned()
        .collect();
    if entries.is_empty() {
        return false;
    }
    let hook = {
        let borrowed = state.borrow();
        let shared = borrowed.shared.borrow();
        shared.idb_hook.clone()
    };
    let Some(hook) = hook else {
        return false;
    };
    let mut fired = false;
    for entry in &entries {
        let origin = hook(&entry.origin);
        let exists = origin
            .maps
            .borrow()
            .get_db(&origin.context, &entry.origin, &entry.name)
            .is_some();
        if exists {
            continue;
        }
        entry.closed.set(true);
        let Some(db_obj) =
            get_from_refs(state, &entry.refs_key, ctx).and_then(|v| v.as_object())
        else {
            continue;
        };
        let target = BoaValue::from(db_obj);
        let (event_obj, event_state) =
            idb_event_object(ctx, state, "close", &target, &[]);
        if dispatch_db_connection_event(
            ctx,
            state,
            entry,
            &event_obj,
            &event_state,
            "close",
            2,
            &target,
        ) {
            fired = true;
        }
    }
    if fired {
        // A forced close may unblock a pending upgrade/delete.
        process_idb_pending(ctx, state);
    }
    fired
}

/// M231: bubble one `error` / `abort` event from a
/// transaction to its database connection (phase BUBBLING,
/// `target` unchanged), unless propagation was stopped.
fn bubble_idb_event_to_db(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    tx_state: &Rc<RefCell<IdbTxState>>,
    tx_target: &BoaValue,
    event_obj: &JsObject,
    event_state: &Rc<RefCell<EventState>>,
    event_type: &str,
) {
    if event_state.borrow().propagation_stopped {
        return;
    }
    let db_key = tx_state.borrow().db_key.clone();
    let Some(db_obj) = get_from_refs(state, &db_key, ctx).and_then(|v| v.as_object()) else {
        return;
    };
    let Some(data) = db_obj.downcast_ref::<IdbDbData>() else {
        return;
    };
    let data = data.clone();
    let entry = connection_entry(state, data.conn_id).unwrap_or(IdbConnectionEntry {
        conn_id: data.conn_id,
        name: data.name.clone(),
        origin: String::new(),
        context: String::new(),
        refs_key: db_key,
        closed: data.closed.clone(),
        established: data.established.clone(),
        listeners: data.listeners.clone(),
        on_close: data.on_close.clone(),
        on_versionchange: data.on_versionchange.clone(),
        on_abort: data.on_abort.clone(),
        on_error: data.on_error.clone(),
    });
    dispatch_db_connection_event(
        ctx,
        state,
        &entry,
        event_obj,
        event_state,
        event_type,
        3,
        tx_target,
    );
}

// ---------------------------------------------------------------------------
// The `indexedDB` factory
// ---------------------------------------------------------------------------

/// The factory object (methods resolve the hook + origin on
/// every call, so the same object serves every origin of the
/// realm — like the storage protos).
fn build_idb_factory(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    parent: &JsObject,
) -> Result<JsObject, JsError> {
    let factory = JsObject::from_proto_and_data(Some(parent.clone()), ());
    set_method(&factory, ctx, state, "open", 2, move |_this, args, state, ctx| {
        idb_open(args, state, ctx)
    });
    set_method(&factory, ctx, state, "databases", 0, move |_this, _args, state, ctx| {
        idb_databases(state, ctx)
    });
    set_method(
        &factory,
        ctx,
        state,
        "deleteDatabase",
        1,
        move |_this, args, state, ctx| idb_delete_database(args, state, ctx),
    );
    // M241: indexedDB.cmp(first, second) — key comparison
    // (-1/0/1); invalid keys throw DataError (spec).
    set_method(&factory, ctx, state, "cmp", 2, move |_this, args, _state, ctx| {
        let first = boa_to_idb_key(
            args.first().unwrap_or(&BoaValue::undefined()),
            ctx,
        )?;
        let second = boa_to_idb_key(
            args.get(1).unwrap_or(&BoaValue::undefined()),
            ctx,
        )?;
        Ok(BoaValue::from(match first.cmp(&second) {
            std::cmp::Ordering::Less => -1.0,
            std::cmp::Ordering::Equal => 0.0,
            std::cmp::Ordering::Greater => 1.0,
        }))
    });
    Ok(factory)
}

/// The factory accessor's target: fail closed on opaque
/// origins / missing hook, else the stored factory object.
fn idb_factory(state: &Rc<RefCell<HostState>>, ctx: &mut Context) -> Result<BoaValue, BoaError> {
    let _origin = idb_origin(ctx, state)?;
    get_from_refs(state, "__idb_factory", ctx)
        .and_then(|v| v.as_object())
        .map(BoaValue::from)
        .ok_or_else(|| type_error("indexedDB factory not installed"))
}

fn idb_open(
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let name = arg_string(args, 0, ctx)?;
    let version: Option<u64> = match args.get(1) {
        None => None,
        Some(v) if v.is_undefined() => None,
        Some(v) => {
            let Some(n) = v.as_number() else {
                return Err(named_error(ctx, 
                    "TypeError",
                    "The version must be a number",
                ));
            };
            if !n.is_finite() || n < 1.0 || n.fract() != 0.0 {
                return Err(named_error(ctx, 
                    "TypeError",
                    "The version must be an integer >= 1",
                ));
            }
            Some(n as u64)
        }
    };
    let origin = idb_origin(ctx, state)?;
    // M231: an upgrade (or any open queued behind a pending
    // upgrade/delete of the same database) waits for other
    // established connections of this realm to close. With
    // no blockers the outcome applies synchronously, exactly
    // as before (the driver restore determinism).
    let (exists, cur_version) = {
        let maps = origin.maps.borrow();
        match maps.get_db(&origin.context, &origin.origin, &name) {
            Some(db) => (true, db.version),
            None => (false, 0),
        }
    };
    let needs_upgrade = exists && version.map_or(false, |v| v > cur_version);
    let pending_exists = state.borrow().idb_pending.iter().any(|p| {
        p.context == origin.context && p.origin == origin.origin && p.name == name
    });
    let (req_obj, req_state) = new_idb_request(
        ctx,
        state,
        IdbRequestResult::Db,
        None,
        None,
        None,
        false,
        None,
        true,
    )?;
    let req_id = req_state.borrow().id;
    let db_obj = new_idb_db_object(ctx, state, &name, req_id)?;
    let entry = {
        let data = db_obj
            .downcast_ref::<IdbDbData>()
            .expect("fresh IDBDatabase object")
            .clone();
        IdbConnectionEntry {
            conn_id: req_id,
            name: name.clone(),
            origin: origin.origin.clone(),
            context: origin.context.clone(),
            refs_key: format!("__idb_db_{req_id}"),
            closed: data.closed.clone(),
            established: data.established.clone(),
            listeners: data.listeners.clone(),
            on_close: data.on_close.clone(),
            on_versionchange: data.on_versionchange.clone(),
            on_abort: data.on_abort.clone(),
            on_error: data.on_error.clone(),
        }
    };
    store_in_refs(state, &format!("__idb_db_{req_id}"), BoaValue::from(db_obj), ctx);
    state.borrow_mut().idb_connections.push(entry);
    let blockers = blocking_connections(state, &origin.context, &origin.origin, &name, req_id);
    if pending_exists || (needs_upgrade && !blockers.is_empty()) {
        state.borrow_mut().idb_pending.push(IdbPendingRequest {
            req_id,
            name: name.clone(),
            origin: origin.origin.clone(),
            context: origin.context.clone(),
            kind: IdbPendingKind::Open { version },
            old_version: cur_version,
            new_version: version,
            // A plain open queued behind another request
            // fires no versionchange/blocked of its own.
            notified: !needs_upgrade,
        });
        schedule_idb_lifecycle(ctx, state);
    } else {
        apply_idb_open(ctx, state, req_id, &name, &origin, version);
    }
    Ok(BoaValue::from(req_obj))
}

fn idb_databases(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let origin = idb_origin(ctx, state)?;
    let list = origin.maps.borrow().databases(&origin.context, &origin.origin);
    // Build the entries first — the `from_iter` closure would
    // borrow `ctx` while `from_iter` also takes it.
    let mut entries: Vec<BoaValue> = Vec::with_capacity(list.len());
    for (name, version) in &list {
        let obj = ObjectInitializer::new(ctx).build();
        let _ = obj.set(js_string!("name"), js_str(name), false, ctx);
        let _ = obj.set(
            js_string!("version"),
            BoaValue::from(*version as f64),
            false,
            ctx,
        );
        entries.push(BoaValue::from(obj));
    }
    let array = JsArray::from_iter(entries, ctx);
    promise_resolve(ctx, BoaValue::from(array))
}

fn idb_delete_database(
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let name = arg_string(args, 0, ctx)?;
    let origin = idb_origin(ctx, state)?;
    let (req_obj, req_state) = new_idb_request(
        ctx,
        state,
        IdbRequestResult::Undefined,
        None,
        None,
        None,
        false,
        None,
        true,
    )?;
    let req_id = req_state.borrow().id;
    // M231: with other established connections open (or a
    // pending upgrade/delete ahead of it), the delete waits:
    // `versionchange` (newVersion null) fires at the
    // blockers, `blocked` at this request if they stay open.
    // With no blockers it applies synchronously, as before —
    // the driver fires this without awaiting it, and the
    // next `open()` must already see the database gone.
    let cur_version = origin
        .maps
        .borrow()
        .get_db(&origin.context, &origin.origin, &name)
        .map(|db| db.version);
    let pending_exists = state.borrow().idb_pending.iter().any(|p| {
        p.context == origin.context && p.origin == origin.origin && p.name == name
    });
    let blockers = blocking_connections(state, &origin.context, &origin.origin, &name, req_id);
    if cur_version.is_some() && (pending_exists || !blockers.is_empty()) {
        state.borrow_mut().idb_pending.push(IdbPendingRequest {
            req_id,
            name: name.clone(),
            origin: origin.origin.clone(),
            context: origin.context.clone(),
            kind: IdbPendingKind::Delete,
            old_version: cur_version.unwrap_or(0),
            new_version: None,
            notified: false,
        });
        schedule_idb_lifecycle(ctx, state);
    } else {
        apply_idb_delete(ctx, state, req_id, &name, &origin);
    }
    Ok(BoaValue::from(req_obj))
}

// ---------------------------------------------------------------------------
// `IDBRequest` prototype
// ---------------------------------------------------------------------------

fn build_idb_request_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    parent: &JsObject,
) -> Result<JsObject, JsError> {
    // M242: IDBRequest/IDBDatabase/IDBTransaction :
    // EventTarget.
    let proto = JsObject::from_proto_and_data(Some(parent.clone()), ());

    let get = native_fn(ctx, "get result", 0, state, |this, _args, state, ctx| {
        let req = this_request(this)?;
        let (done, errored, result, id) = {
            let borrowed = req.borrow();
            (
                borrowed.done,
                borrowed.error.is_some(),
                borrowed.result.clone(),
                borrowed.id,
            )
        };
        if !done || errored {
            return Ok(BoaValue::undefined());
        }
        match result {
            IdbRequestResult::Undefined => Ok(BoaValue::undefined()),
            IdbRequestResult::Null => Ok(BoaValue::null()),
            IdbRequestResult::Value(v) => idb_value_to_boa(&v, ctx),
            IdbRequestResult::Db => match get_from_refs(state, &format!("__idb_db_{id}"), ctx)
                .and_then(|v| v.as_object())
            {
                Some(obj) => Ok(BoaValue::from(obj)),
                None => Ok(BoaValue::undefined()),
            },
            IdbRequestResult::Cursor => {
                match get_from_refs(state, &format!("__idb_cursor_{id}"), ctx)
                    .and_then(|v| v.as_object())
                {
                    Some(obj) => Ok(BoaValue::from(obj)),
                    None => Ok(BoaValue::undefined()),
                }
            }
        }
    });
    define_accessor(&proto, "result", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get error", 0, state, |this, _args, _state, ctx| {
        let req = this_request(this)?;
        let error = req.borrow().error.clone();
        match error {
            None => Ok(BoaValue::null()),
            Some((name, message)) => construct_dom_exception(ctx, &name, &message)
                .or_else(|_| {
                    let err = BoaError::from_native(
                        JsNativeError::typ().with_message(format!("{name}: {message}")),
                    );
                    err.into_opaque(ctx)
                })
        }
    });
    define_accessor(&proto, "error", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get readyState", 0, state, |this, _args, _state, _ctx| {
        let req = this_request(this)?;
        Ok(js_str(if req.borrow().done { "done" } else { "pending" }))
    });
    define_accessor(&proto, "readyState", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get source", 0, state, |this, _args, state, ctx| {
        let req = this_request(this)?;
        let key = req.borrow().source_key.clone();
        match key {
            Some(key) => match get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
                Some(obj) => Ok(BoaValue::from(obj)),
                None => Ok(BoaValue::null()),
            },
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "source", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get transaction", 0, state, |this, _args, state, ctx| {
        let req = this_request(this)?;
        let borrowed = req.borrow();
        if !borrowed.upgrade_active {
            return Ok(BoaValue::null());
        }
        let Some((_, _, tx)) = borrowed.upgrade.clone() else {
            return Ok(BoaValue::null());
        };
        let tx_id = tx.borrow().id;
        drop(borrowed);
        match get_from_refs(state, &format!("__idb_tx_{tx_id}"), ctx).and_then(|v| v.as_object())
        {
            Some(obj) => Ok(BoaValue::from(obj)),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "transaction", Some(get), None, ctx)?;

    for (prop, field) in [
        ("onsuccess", 0u8),
        ("onerror", 1u8),
        ("onupgradeneeded", 2u8),
        ("onblocked", 3u8),
    ] {
        let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _args, state, ctx| {
            let req = this_request(this)?;
            let id = match field {
                0 => req.borrow().on_success,
                1 => req.borrow().on_error,
                3 => req.borrow().on_blocked,
                _ => req.borrow().on_upgrade,
            };
            Ok(get_idb_callback(state, id, ctx))
        });
        let set = native_fn(ctx, &format!("set {prop}"), 1, state, move |this, args, state, ctx| {
            let req = this_request(this)?;
            let value = args.first().cloned().unwrap_or_default();
            let mut borrowed = req.borrow_mut();
            let slot = match field {
                0 => &mut borrowed.on_success,
                1 => &mut borrowed.on_error,
                3 => &mut borrowed.on_blocked,
                _ => &mut borrowed.on_upgrade,
            };
            *slot = set_idb_callback(state, *slot, &value, ctx);
            Ok(BoaValue::undefined())
        });
        define_accessor(&proto, prop, Some(get), Some(set), ctx)?;
    }

    set_method(
        &proto,
        ctx,
        state,
        "addEventListener",
        2,
        move |this, args, state, ctx| {
            let req = this_request(this)?;
            idb_add_event_listener(&mut req.borrow_mut().listeners, state, args, ctx);
            Ok(BoaValue::undefined())
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "removeEventListener",
        2,
        move |this, args, state, ctx| {
            let req = this_request(this)?;
            idb_remove_event_listener(&mut req.borrow_mut().listeners, state, args, ctx);
            Ok(BoaValue::undefined())
        },
    );
    Ok(proto)
}

// ---------------------------------------------------------------------------
// `IDBDatabase` prototype
// ---------------------------------------------------------------------------

/// The active versionchange transaction for a database, or
/// `InvalidStateError` when no upgrade is in progress.
fn upgrade_tx_for(
    state: &Rc<RefCell<HostState>>,
    db_name: &str,
    ctx: &mut Context,
    what: &str,
) -> Result<Rc<RefCell<IdbTxState>>, BoaError> {
    let Some(tx_obj) = get_from_refs(state, &format!("__idb_upgrade_{db_name}"), ctx)
        .and_then(|v| v.as_object())
    else {
        return Err(named_error(ctx, 
            "InvalidStateError",
            format!("{what} can only be called during a versionchange transaction"),
        ));
    };
    let Some(data) = tx_obj.downcast_ref::<IdbTxData>() else {
        return Err(named_error(ctx, 
            "InvalidStateError",
            format!("{what} can only be called during a versionchange transaction"),
        ));
    };
    Ok(data.state.clone())
}

fn build_idb_db_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    parent: &JsObject,
) -> Result<JsObject, JsError> {
    // M242: IDBRequest/IDBDatabase/IDBTransaction :
    // EventTarget.
    let proto = JsObject::from_proto_and_data(Some(parent.clone()), ());

    let get = native_fn(ctx, "get name", 0, state, |this, _args, _state, _ctx| {
        let db = this_db(this)?;
        Ok(js_str(&db.name))
    });
    define_accessor(&proto, "name", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get version", 0, state, |this, _args, state, ctx| {
        let db = this_db(this)?;
        let origin = idb_origin(ctx, state)?;
        let version = origin
            .maps
            .borrow()
            .get_db(&origin.context, &origin.origin, &db.name)
            .map(|d| d.version)
            .unwrap_or(0);
        Ok(BoaValue::from(version as f64))
    });
    define_accessor(&proto, "version", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get objectStoreNames", 0, state, |this, _args, state, ctx| {
        let db = this_db(this)?;
        let origin = idb_origin(ctx, state)?;
        let names = origin
            .maps
            .borrow()
            .get_db(&origin.context, &origin.origin, &db.name)
            .map(|d| d.store_names())
            .unwrap_or_default();
        Ok(string_array(&names, ctx))
    });
    define_accessor(&proto, "objectStoreNames", Some(get), None, ctx)?;

    set_method(
        &proto,
        ctx,
        state,
        "transaction",
        2,
        move |this, args, state, ctx| {
            let db = this_db(this)?;
            if db.closed.get() {
                return Err(named_error(ctx, 
                    "InvalidStateError",
                    "The database connection is closed",
                ));
            }
            // No new transaction may start during an upgrade.
            if get_from_refs(state, &format!("__idb_upgrade_{}", db.name), ctx)
                .and_then(|v| v.as_object())
                .is_some()
            {
                return Err(named_error(ctx, 
                    "InvalidStateError",
                    "A transaction cannot be created during a versionchange transaction",
                ));
            }
            let mode = match args.get(1) {
                None => "readonly".to_string(),
                Some(v) if v.is_undefined() => "readonly".to_string(),
                Some(v) => {
                    let m = v.to_string(ctx)?.to_std_string_lossy();
                    if m != "readonly" && m != "readwrite" {
                        return Err(named_error(ctx, 
                            "TypeError",
                            "The transaction mode must be \"readonly\" or \"readwrite\"",
                        ));
                    }
                    m
                }
            };
            let store_names: Vec<String> = match args.get(0) {
                None => Vec::new(),
                Some(v) if v.is_undefined() => Vec::new(),
                Some(v) => {
                    if let Some(s) = v.as_string() {
                        vec![s.to_std_string_lossy()]
                    } else if let Some(obj) = v.as_object() {
                        if !obj.is_array() {
                            return Err(named_error(ctx, 
                                "TypeError",
                                "storeNames must be a string or an array of strings",
                            ));
                        }
                        let len = get_prop(&obj, "length", ctx)?
                            .as_number()
                            .unwrap_or(0.0)
                            .max(0.0) as usize;
                        let mut names = Vec::with_capacity(len);
                        for i in 0..len {
                            let item = obj.get(JsString::from(i.to_string()), ctx)?;
                            names.push(item.to_string(ctx)?.to_std_string_lossy());
                        }
                        names
                    } else {
                        return Err(named_error(ctx, 
                            "TypeError",
                            "storeNames must be a string or an array of strings",
                        ));
                    }
                }
            };
            if store_names.is_empty() {
                return Err(named_error(ctx, 
                    "InvalidAccessError",
                    "The transaction must cover at least one object store",
                ));
            }
            let origin = idb_origin(ctx, state)?;
            {
                let maps = origin.maps.borrow();
                let Some(db_entry) =
                    maps.get_db(&origin.context, &origin.origin, &db.name)
                else {
                    return Err(named_error(ctx, 
                        "InvalidStateError",
                        "The database no longer exists",
                    ));
                };
                for name in &store_names {
                    if db_entry.store(name).is_none() {
                        return Err(named_error(ctx, 
                            "NotFoundError",
                            format!("No object store named \"{name}\""),
                        ));
                    }
                }
            }
            let tx_id = next_ref_id(state);
            let tx_state = Rc::new(RefCell::new(IdbTxState {
                id: tx_id,
                db_name: db.name.clone(),
                store_names: store_names.clone(),
                mode,
                versionchange: false,
                pending: 0,
                active: true,
                error: None,
                listeners: Vec::new(),
                on_complete: None,
                on_error: None,
                on_abort: None,
                db_key: format!("__idb_txdb_{tx_id}"),
            }));
            let tx_obj = new_idb_tx_object(ctx, state, tx_state)?;
            store_in_refs(state, &format!("__idb_txdb_{tx_id}"), this.clone(), ctx);
            Ok(BoaValue::from(tx_obj))
        },
    );

    set_method(&proto, ctx, state, "close", 0, move |this, _args, state, ctx| {
        let db = this_db(this)?;
        // M231: closing may unblock a pending upgrade/delete.
        // No `close` event here — spec fires it only on
        // abnormal closure (see `check_idb_forced_close`).
        if !db.closed.get() {
            db.closed.set(true);
            schedule_idb_lifecycle(ctx, state);
        }
        Ok(BoaValue::undefined())
    });

    set_method(
        &proto,
        ctx,
        state,
        "createObjectStore",
        2,
        move |this, args, state, ctx| {
            let db = this_db(this)?;
            if db.closed.get() {
                return Err(named_error(ctx, 
                    "InvalidStateError",
                    "The database connection is closed",
                ));
            }
            let tx = upgrade_tx_for(state, &db.name, ctx, "createObjectStore")?;
            let store_name = arg_string(args, 0, ctx)?;
            let (key_path, auto_increment) = match args.get(1).and_then(|v| v.as_object()) {
                Some(options) => {
                    let kp = match get_prop(&options, "keyPath", ctx) {
                        Ok(v) => parse_key_path(&v, ctx)?,
                        Err(_) => None,
                    };
                    let auto = get_bool_prop(&options, "autoIncrement", ctx).unwrap_or(false);
                    (kp, auto)
                }
                None => (None, false),
            };
            let origin = idb_origin(ctx, state)?;
            {
                let mut maps = origin.maps.borrow_mut();
                let Some(db_entry) =
                    maps.get_db_mut(&origin.context, &origin.origin, &db.name)
                else {
                    return Err(named_error(ctx, 
                        "InvalidStateError",
                        "The database no longer exists",
                    ));
                };
                if db_entry.store(&store_name).is_none()
                    && db_entry.stores.len() >= MAX_IDB_STORES_PER_DB
                {
                    return Err(named_error(ctx,
                        "QuotaExceededError",
                        "Too many object stores in this database",
                    ));
                }
                if db_entry
                    .create_store(&store_name, key_path, auto_increment)
                    .is_err()
                {
                    return Err(named_error(ctx, 
                        "ConstraintError",
                        format!("An object store named \"{store_name}\" already exists"),
                    ));
                }
            }
            let store_obj =
                new_idb_store_object(ctx, state, &db.name, &store_name, tx)?;
            Ok(BoaValue::from(store_obj))
        },
    );

    set_method(
        &proto,
        ctx,
        state,
        "deleteObjectStore",
        1,
        move |this, args, state, ctx| {
            let db = this_db(this)?;
            if db.closed.get() {
                return Err(named_error(ctx, 
                    "InvalidStateError",
                    "The database connection is closed",
                ));
            }
            let _tx = upgrade_tx_for(state, &db.name, ctx, "deleteObjectStore")?;
            let store_name = arg_string(args, 0, ctx)?;
            let origin = idb_origin(ctx, state)?;
            let mut maps = origin.maps.borrow_mut();
            let Some(db_entry) = maps.get_db_mut(&origin.context, &origin.origin, &db.name)
            else {
                return Err(named_error(ctx, 
                    "InvalidStateError",
                    "The database no longer exists",
                ));
            };
            if !db_entry.delete_store(&store_name) {
                return Err(named_error(ctx, 
                    "NotFoundError",
                    format!("No object store named \"{store_name}\""),
                ));
            }
            Ok(BoaValue::undefined())
        },
    );

    // M221 EventTarget surface; M231 lifecycle events
    // (versionchange / close / error / abort bubbling) are
    // dispatched for real over the connection registry.
    set_method(&proto, ctx, state, "addEventListener", 2, move |this, args, state, ctx| {
        let db = this_db(this)?;
        idb_add_event_listener(&mut db.listeners.borrow_mut(), state, args, ctx);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "removeEventListener", 2, move |this, args, state, ctx| {
        let db = this_db(this)?;
        idb_remove_event_listener(&mut db.listeners.borrow_mut(), state, args, ctx);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "dispatchEvent", 1, move |this, args, state, ctx| {
        let db = this_db(this)?;
        let Some(arg) = args.first() else {
            return Err(type_error("dispatchEvent requires an Event argument"));
        };
        let event_state = this_event_state(arg)?;
        if event_state.borrow().dispatching {
            return Err(throw_dom_exception(
                ctx,
                "InvalidStateError",
                "Event is already being dispatched",
            ));
        }
        let Some(event_obj) = arg.as_object() else {
            return Err(type_error("dispatchEvent requires an Event argument"));
        };
        let event_type = event_state.borrow().event_type.clone();
        let on_handler = match event_type.as_str() {
            "close" => db.on_close.get(),
            "versionchange" => db.on_versionchange.get(),
            "abort" => db.on_abort.get(),
            "error" => db.on_error.get(),
            _ => None,
        };
        let listeners = db.listeners.borrow().clone();
        let once_fired = dispatch_idb_event(
            ctx, state, this, &event_obj, on_handler, &listeners, &event_type, &event_state,
        );
        drop_once_listeners(state, &mut db.listeners.borrow_mut(), &once_fired, ctx);
        Ok(js_bool(
            !(event_state.borrow().cancelable && event_state.borrow().default_prevented),
        ))
    });
    for prop in ["onclose", "onversionchange", "onabort", "onerror"] {
        let get = native_fn(ctx, "get onhandler", 0, state, move |this, _args, state, ctx| {
            let db = this_db(this)?;
            let id = match prop {
                "onclose" => db.on_close.get(),
                "onversionchange" => db.on_versionchange.get(),
                "onabort" => db.on_abort.get(),
                _ => db.on_error.get(),
            };
            Ok(get_idb_callback(state, id, ctx))
        });
        let set = native_fn(ctx, "set onhandler", 1, state, move |this, args, state, ctx| {
            let db = this_db(this)?;
            let cell = match prop {
                "onclose" => &db.on_close,
                "onversionchange" => &db.on_versionchange,
                "onabort" => &db.on_abort,
                _ => &db.on_error,
            };
            let value = args.first().cloned().unwrap_or(BoaValue::undefined());
            cell.set(set_idb_callback(state, cell.get(), &value, ctx));
            Ok(BoaValue::undefined())
        });
        define_accessor(&proto, prop, Some(get), Some(set), ctx)?;
    }
    Ok(proto)
}

// ---------------------------------------------------------------------------
// `IDBTransaction` prototype
// ---------------------------------------------------------------------------

fn build_idb_tx_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    parent: &JsObject,
) -> Result<JsObject, JsError> {
    // M242: IDBRequest/IDBDatabase/IDBTransaction :
    // EventTarget.
    let proto = JsObject::from_proto_and_data(Some(parent.clone()), ());

    let get = native_fn(ctx, "get db", 0, state, |this, _args, state, ctx| {
        let tx = this_tx(this)?;
        let key = tx.borrow().db_key.clone();
        match get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
            Some(obj) => Ok(BoaValue::from(obj)),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "db", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get mode", 0, state, |this, _args, _state, _ctx| {
        let tx = this_tx(this)?;
        let mode = tx.borrow().mode.clone();
        Ok(js_str(&mode))
    });
    define_accessor(&proto, "mode", Some(get), None, ctx)?;

    let get = native_fn(
        ctx,
        "get objectStoreNames",
        0,
        state,
        |this, _args, state, ctx| {
            let tx = this_tx(this)?;
            let (versionchange, names, db_name) = {
                let borrowed = tx.borrow();
                (
                    borrowed.versionchange,
                    borrowed.store_names.clone(),
                    borrowed.db_name.clone(),
                )
            };
            if versionchange {
                let origin = idb_origin(ctx, state)?;
                let names = origin
                    .maps
                    .borrow()
                    .get_db(&origin.context, &origin.origin, &db_name)
                    .map(|d| d.store_names())
                    .unwrap_or_default();
                Ok(string_array(&names, ctx))
            } else {
                Ok(string_array(&names, ctx))
            }
        },
    );
    define_accessor(&proto, "objectStoreNames", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get error", 0, state, |this, _args, _state, ctx| {
        let tx = this_tx(this)?;
        let error = tx.borrow().error.clone();
        match error {
            None => Ok(BoaValue::null()),
            Some((name, message)) => construct_dom_exception(ctx, &name, &message)
                .or_else(|_| {
                    let err = BoaError::from_native(
                        JsNativeError::typ().with_message(format!("{name}: {message}")),
                    );
                    err.into_opaque(ctx)
                })
        }
    });
    define_accessor(&proto, "error", Some(get), None, ctx)?;

    for (prop, field) in [
        ("oncomplete", 0u8),
        ("onerror", 1u8),
        ("onabort", 2u8),
    ] {
        let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _args, state, ctx| {
            let tx = this_tx(this)?;
            let id = match field {
                0 => tx.borrow().on_complete,
                1 => tx.borrow().on_error,
                _ => tx.borrow().on_abort,
            };
            Ok(get_idb_callback(state, id, ctx))
        });
        let set = native_fn(ctx, &format!("set {prop}"), 1, state, move |this, args, state, ctx| {
            let tx = this_tx(this)?;
            let value = args.first().cloned().unwrap_or_default();
            let mut borrowed = tx.borrow_mut();
            let slot = match field {
                0 => &mut borrowed.on_complete,
                1 => &mut borrowed.on_error,
                _ => &mut borrowed.on_abort,
            };
            *slot = set_idb_callback(state, *slot, &value, ctx);
            Ok(BoaValue::undefined())
        });
        define_accessor(&proto, prop, Some(get), Some(set), ctx)?;
    }

    set_method(
        &proto,
        ctx,
        state,
        "objectStore",
        1,
        move |this, args, state, ctx| {
            let tx = this_tx(this)?;
            let name = arg_string(args, 0, ctx)?;
            let (active, versionchange, in_scope, db_name) = {
                let borrowed = tx.borrow();
                (
                    borrowed.active,
                    borrowed.versionchange,
                    borrowed.store_names.contains(&name),
                    borrowed.db_name.clone(),
                )
            };
            if !active {
                return Err(named_error(ctx, 
                    "InvalidStateError",
                    "The transaction is not active",
                ));
            }
            if !versionchange && !in_scope {
                return Err(named_error(ctx, 
                    "NotFoundError",
                    format!("The transaction does not cover object store \"{name}\""),
                ));
            }
            let origin = idb_origin(ctx, state)?;
            let exists = origin
                .maps
                .borrow()
                .get_db(&origin.context, &origin.origin, &db_name)
                .map_or(false, |d| d.store(&name).is_some());
            if !exists {
                return Err(named_error(ctx, 
                    "NotFoundError",
                    format!("No object store named \"{name}\""),
                ));
            }
            let store_obj = new_idb_store_object(ctx, state, &db_name, &name, tx)?;
            Ok(BoaValue::from(store_obj))
        },
    );

    set_method(&proto, ctx, state, "abort", 0, move |this, _args, state, ctx| {
        let tx = this_tx(this)?;
        let (active, tx_id) = {
            let borrowed = tx.borrow();
            (borrowed.active, borrowed.id)
        };
        if !active {
            return Err(named_error(ctx, 
                "InvalidStateError",
                "The transaction is not active",
            ));
        }
        tx.borrow_mut().active = false;
        schedule_idb_tx_abort(ctx, state, tx_id, true);
        Ok(BoaValue::undefined())
    });

    set_method(
        &proto,
        ctx,
        state,
        "addEventListener",
        2,
        move |this, args, state, ctx| {
            let tx = this_tx(this)?;
            idb_add_event_listener(&mut tx.borrow_mut().listeners, state, args, ctx);
            Ok(BoaValue::undefined())
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "removeEventListener",
        2,
        move |this, args, state, ctx| {
            let tx = this_tx(this)?;
            idb_remove_event_listener(&mut tx.borrow_mut().listeners, state, args, ctx);
            Ok(BoaValue::undefined())
        },
    );
    Ok(proto)
}

// ---------------------------------------------------------------------------
// `IDBObjectStore` prototype
// ---------------------------------------------------------------------------

/// Validate a store operation's transaction: the store still
/// exists and the transaction is active; writes additionally
/// require a non-readonly mode.
fn check_store_tx(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    db_name: &str,
    store_name: &str,
    tx: &Rc<RefCell<IdbTxState>>,
    write: bool,
) -> Result<IdbOrigin, BoaError> {
    let origin = idb_origin(ctx, state)?;
    let (active, mode) = {
        let borrowed = tx.borrow();
        (borrowed.active, borrowed.mode.clone())
    };
    if !active {
        return Err(named_error(ctx, 
            "InvalidStateError",
            "The transaction is not active",
        ));
    }
    if write && mode == "readonly" {
        return Err(named_error(ctx, 
            "ReadOnlyError",
            "The transaction is readonly",
        ));
    }
    let exists = origin
        .maps
        .borrow()
        .get_db(&origin.context, &origin.origin, db_name)
        .map_or(false, |d| d.store(store_name).is_some());
    if !exists {
        return Err(named_error(ctx, 
            "InvalidStateError",
            "The object store no longer exists",
        ));
    }
    Ok(origin)
}

/// Create + schedule a request bound to one transaction
/// (pending +1, completed by the GenericJob).
fn store_request(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    tx: &Rc<RefCell<IdbTxState>>,
    result: IdbRequestResult,
    error: Option<(String, String)>,
    source_key: Option<String>,
) -> Result<JsObject, BoaError> {
    tx.borrow_mut().pending += 1;
    let (req_obj, req_state) = new_idb_request(
        ctx,
        state,
        result,
        error,
        Some(tx.clone()),
        None,
        false,
        source_key,
        false,
    )?;
    let req_id = req_state.borrow().id;
    schedule_idb_completion(ctx, state, req_id);
    Ok(req_obj)
}

/// Store `this` (a store / index object) in `__veyra_refs`
/// under a fresh key, for a request's `source` getter.
fn source_key_for(
    state: &Rc<RefCell<HostState>>,
    this: &BoaValue,
    ctx: &mut Context,
) -> String {
    let key = format!("__idb_src_{}", next_ref_id(state));
    store_in_refs(state, &key, this.clone(), ctx);
    key
}

fn idb_op_error(err: IdbOpError) -> (String, String) {
    match err {
        IdbOpError::Duplicate => (
            "ConstraintError".to_string(),
            "A record with this key already exists".to_string(),
        ),
        IdbOpError::NoKey => (
            "DataError".to_string(),
            "No key could be derived for this record".to_string(),
        ),
        IdbOpError::InvalidKey => (
            "DataError".to_string(),
            "The key is not valid for this object store".to_string(),
        ),
        IdbOpError::UniqueViolation(index) => (
            "ConstraintError".to_string(),
            format!("A record with this value already exists in unique index \"{index}\""),
        ),
        IdbOpError::QuotaExceeded => (
            "QuotaExceededError".to_string(),
            "IndexedDB storage cap exceeded for this object store".to_string(),
        ),
    }
}

fn key_path_to_boa(path: &Option<KeyPath>, ctx: &mut Context) -> BoaValue {
    match path {
        None => BoaValue::null(),
        Some(KeyPath::Single(p)) => js_str(p),
        Some(KeyPath::Array(parts)) => BoaValue::from(JsArray::from_iter(
            parts.iter().map(|p| js_str(p)),
            ctx,
        )),
    }
}

/// Parse a query argument: `undefined`/`null` -> no range;
/// an `IDBKeyRange` object -> its range; anything else -> a
/// single-key range.
fn parse_query_arg(
    value: &BoaValue,
    ctx: &mut Context,
) -> Result<Option<IdbKeyRange>, BoaError> {
    if value.is_undefined() || value.is_null() {
        return Ok(None);
    }
    if let Some(obj) = value.as_object() {
        if let Some(data) = obj.downcast_ref::<IdbRangeData>() {
            return Ok(Some(data.range.clone()));
        }
    }
    let key = boa_to_idb_key(value, ctx)?;
    Ok(Some(IdbKeyRange::only(key)))
}

/// Parse a key argument: a key, never a range (a range here
/// is a `DataError`, as in Chrome).
fn parse_key_arg(value: &BoaValue, ctx: &mut Context) -> Result<IdbKey, BoaError> {
    if let Some(obj) = value.as_object() {
        if obj.downcast_ref::<IdbRangeData>().is_some() {
            return Err(named_error(ctx, 
                "DataError",
                "A key range is not a valid key",
            ));
        }
    }
    boa_to_idb_key(value, ctx)
}

fn build_idb_store_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = ObjectInitializer::new(ctx).build();

    let get = native_fn(ctx, "get name", 0, state, |this, _args, _state, _ctx| {
        let store = this_store(this)?;
        Ok(js_str(&store.store_name))
    });
    define_accessor(&proto, "name", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get keyPath", 0, state, |this, _args, state, ctx| {
        let store = this_store(this)?;
        let origin = idb_origin(ctx, state)?;
        let kp = origin
            .maps
            .borrow()
            .get_db(&origin.context, &origin.origin, &store.db_name)
            .and_then(|d| d.store(&store.store_name))
            .map(|s| s.key_path.clone());
        Ok(key_path_to_boa(&kp.flatten(), ctx))
    });
    define_accessor(&proto, "keyPath", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get autoIncrement", 0, state, |this, _args, state, ctx| {
        let store = this_store(this)?;
        let origin = idb_origin(ctx, state)?;
        let auto = origin
            .maps
            .borrow()
            .get_db(&origin.context, &origin.origin, &store.db_name)
            .and_then(|d| d.store(&store.store_name))
            .map(|s| s.auto_increment)
            .unwrap_or(false);
        Ok(BoaValue::from(auto))
    });
    define_accessor(&proto, "autoIncrement", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get indexNames", 0, state, |this, _args, state, ctx| {
        let store = this_store(this)?;
        let origin = idb_origin(ctx, state)?;
        let names = origin
            .maps
            .borrow()
            .get_db(&origin.context, &origin.origin, &store.db_name)
            .and_then(|d| d.store(&store.store_name))
            .map(|s| s.indexes.iter().map(|i| i.name.clone()).collect::<Vec<_>>())
            .unwrap_or_default();
        Ok(string_array(&names, ctx))
    });
    define_accessor(&proto, "indexNames", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get transaction", 0, state, |this, _args, state, ctx| {
        let store = this_store(this)?;
        let tx_id = store.tx.borrow().id;
        match get_from_refs(state, &format!("__idb_tx_{tx_id}"), ctx).and_then(|v| v.as_object())
        {
            Some(obj) => Ok(BoaValue::from(obj)),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "transaction", Some(get), None, ctx)?;

    // --- writes ---------------------------------------------------------
    for (method, is_put) in [("add", false), ("put", true)] {
        set_method(
            &proto,
            ctx,
            state,
            method,
            2,
            move |this, args, state, ctx| {
                let store_data = this_store(this)?;
                let Some(value) = args.first() else {
                    return Err(named_error(ctx, 
                        "TypeError",
                        format!("{method} requires a value"),
                    ));
                };
                let explicit_key = match args.get(1) {
                    None => None,
                    Some(v) if v.is_undefined() => None,
                    Some(v) => Some(boa_to_idb_key(v, ctx)?),
                };
                let idb_value = clone_js_value(value, ctx)?;
                let origin = check_store_tx(
                    ctx,
                    state,
                    &store_data.db_name,
                    &store_data.store_name,
                    &store_data.tx,
                    true,
                )?;
                let source_key = source_key_for(state, this, ctx);
                let (result, error) = {
                    let mut maps = origin.maps.borrow_mut();
                    let db = maps
                        .get_db_mut(&origin.context, &origin.origin, &store_data.db_name)
                        .ok_or_else(|| {
                            named_error(ctx, "InvalidStateError", "The database no longer exists")
                        })?;
                    let store = db.store_mut(&store_data.store_name).ok_or_else(|| {
                        named_error(ctx, "InvalidStateError", "The object store no longer exists")
                    })?;
                    let outcome = if is_put {
                        store.put(idb_value, explicit_key)
                    } else {
                        store.add(idb_value, explicit_key)
                    };
                    match outcome {
                        Ok(key) => (IdbRequestResult::Value(idb_key_to_value(&key)), None),
                        Err(e) => (IdbRequestResult::Undefined, Some(idb_op_error(e))),
                    }
                };
                let req_obj =
                    store_request(ctx, state, &store_data.tx, result, error, Some(source_key))?;
                Ok(BoaValue::from(req_obj))
            },
        );
    }

    set_method(&proto, ctx, state, "get", 1, move |this, args, state, ctx| {
        let store_data = this_store(this)?;
        let Some(key_arg) = args.first() else {
            return Err(named_error(ctx, "TypeError", "get requires a key"));
        };
        let key = parse_key_arg(key_arg, ctx)?;
        let origin = check_store_tx(
            ctx,
            state,
            &store_data.db_name,
            &store_data.store_name,
            &store_data.tx,
            false,
        )?;
        let source_key = source_key_for(state, this, ctx);
        let result = {
            let maps = origin.maps.borrow();
            let db = maps
                .get_db(&origin.context, &origin.origin, &store_data.db_name)
                .ok_or_else(|| named_error(ctx, "InvalidStateError", "The database no longer exists"))?;
            let store = db.store(&store_data.store_name).ok_or_else(|| {
                named_error(ctx, "InvalidStateError", "The object store no longer exists")
            })?;
            match store.get(&key) {
                Some(v) => IdbRequestResult::Value(v.clone()),
                None => IdbRequestResult::Undefined,
            }
        };
        let req_obj = store_request(ctx, state, &store_data.tx, result, None, Some(source_key))?;
        Ok(BoaValue::from(req_obj))
    });

    set_method(
        &proto,
        ctx,
        state,
        "getAll",
        2,
        move |this, args, state, ctx| {
            let store_data = this_store(this)?;
            let range = parse_query_arg(args.first().unwrap_or(&BoaValue::undefined()), ctx)?;
            let count = parse_count_arg(args.get(1), ctx)?;
            let origin = check_store_tx(
                ctx,
                state,
                &store_data.db_name,
                &store_data.store_name,
                &store_data.tx,
                false,
            )?;
            let source_key = source_key_for(state, this, ctx);
            let result = {
                let maps = origin.maps.borrow();
                let db = maps
                    .get_db(&origin.context, &origin.origin, &store_data.db_name)
                    .ok_or_else(|| {
                        named_error(ctx, "InvalidStateError", "The database no longer exists")
                    })?;
                let store = db.store(&store_data.store_name).ok_or_else(|| {
                    named_error(ctx, "InvalidStateError", "The object store no longer exists")
                })?;
                let mut all = store.get_all(range.as_ref());
                if let Some(n) = count {
                    all.truncate(n);
                }
                IdbRequestResult::Value(IdbValue::Array(
                    all.into_iter().map(|(_, v)| v).collect(),
                ))
            };
            let req_obj =
                store_request(ctx, state, &store_data.tx, result, None, Some(source_key))?;
            Ok(BoaValue::from(req_obj))
        },
    );

    set_method(
        &proto,
        ctx,
        state,
        "getAllKeys",
        2,
        move |this, args, state, ctx| {
            let store_data = this_store(this)?;
            let range = parse_query_arg(args.first().unwrap_or(&BoaValue::undefined()), ctx)?;
            let count = parse_count_arg(args.get(1), ctx)?;
            let origin = check_store_tx(
                ctx,
                state,
                &store_data.db_name,
                &store_data.store_name,
                &store_data.tx,
                false,
            )?;
            let source_key = source_key_for(state, this, ctx);
            let result = {
                let maps = origin.maps.borrow();
                let db = maps
                    .get_db(&origin.context, &origin.origin, &store_data.db_name)
                    .ok_or_else(|| {
                        named_error(ctx, "InvalidStateError", "The database no longer exists")
                    })?;
                let store = db.store(&store_data.store_name).ok_or_else(|| {
                    named_error(ctx, "InvalidStateError", "The object store no longer exists")
                })?;
                let mut all = store.get_all_keys(range.as_ref());
                if let Some(n) = count {
                    all.truncate(n);
                }
                IdbRequestResult::Value(IdbValue::Array(
                    all.into_iter().map(|k| idb_key_to_value(&k)).collect(),
                ))
            };
            let req_obj =
                store_request(ctx, state, &store_data.tx, result, None, Some(source_key))?;
            Ok(BoaValue::from(req_obj))
        },
    );

    set_method(&proto, ctx, state, "count", 1, move |this, args, state, ctx| {
        let store_data = this_store(this)?;
        let range = parse_query_arg(args.first().unwrap_or(&BoaValue::undefined()), ctx)?;
        let origin = check_store_tx(
            ctx,
            state,
            &store_data.db_name,
            &store_data.store_name,
            &store_data.tx,
            false,
        )?;
        let source_key = source_key_for(state, this, ctx);
        let result = {
            let maps = origin.maps.borrow();
            let db = maps
                .get_db(&origin.context, &origin.origin, &store_data.db_name)
                .ok_or_else(|| named_error(ctx, "InvalidStateError", "The database no longer exists"))?;
            let store = db.store(&store_data.store_name).ok_or_else(|| {
                named_error(ctx, "InvalidStateError", "The object store no longer exists")
            })?;
            IdbRequestResult::Value(IdbValue::Number(store.count(range.as_ref()) as f64))
        };
        let req_obj = store_request(ctx, state, &store_data.tx, result, None, Some(source_key))?;
        Ok(BoaValue::from(req_obj))
    });

    set_method(
        &proto,
        ctx,
        state,
        "delete",
        1,
        move |this, args, state, ctx| {
            let store_data = this_store(this)?;
            let Some(key_arg) = args.first() else {
                return Err(named_error(ctx, "TypeError", "delete requires a key"));
            };
            let key = parse_key_arg(key_arg, ctx)?;
            let origin = check_store_tx(
                ctx,
                state,
                &store_data.db_name,
                &store_data.store_name,
                &store_data.tx,
                true,
            )?;
            let source_key = source_key_for(state, this, ctx);
            {
                let mut maps = origin.maps.borrow_mut();
                let db = maps
                    .get_db_mut(&origin.context, &origin.origin, &store_data.db_name)
                    .ok_or_else(|| {
                        named_error(ctx, "InvalidStateError", "The database no longer exists")
                    })?;
                let store = db.store_mut(&store_data.store_name).ok_or_else(|| {
                    named_error(ctx, "InvalidStateError", "The object store no longer exists")
                })?;
                store.delete(&key);
            }
            let req_obj = store_request(
                ctx,
                state,
                &store_data.tx,
                IdbRequestResult::Undefined,
                None,
                Some(source_key),
            )?;
            Ok(BoaValue::from(req_obj))
        },
    );

    set_method(&proto, ctx, state, "clear", 0, move |this, _args, state, ctx| {
        let store_data = this_store(this)?;
        let origin = check_store_tx(
            ctx,
            state,
            &store_data.db_name,
            &store_data.store_name,
            &store_data.tx,
            true,
        )?;
        let source_key = source_key_for(state, this, ctx);
        {
            let mut maps = origin.maps.borrow_mut();
            let db = maps
                .get_db_mut(&origin.context, &origin.origin, &store_data.db_name)
                .ok_or_else(|| named_error(ctx, "InvalidStateError", "The database no longer exists"))?;
            let store = db.store_mut(&store_data.store_name).ok_or_else(|| {
                named_error(ctx, "InvalidStateError", "The object store no longer exists")
            })?;
            store.clear();
        }
        let req_obj = store_request(
            ctx,
            state,
            &store_data.tx,
            IdbRequestResult::Undefined,
            None,
            Some(source_key),
        )?;
        Ok(BoaValue::from(req_obj))
    });

    // M242: openKeyCursor existed only on IDBIndex; the
    // store surface gets it too (key-only cursor →
    // IDBCursor, not IDBCursorWithValue).
    for (method, key_only) in [("openCursor", false), ("openKeyCursor", true)] {
    set_method(
        &proto,
        ctx,
        state,
        method,
        2,
        move |this, args, state, ctx| {
            let store_data = this_store(this)?;
            let (range, direction) = parse_cursor_args(args, ctx)?;
            let origin = check_store_tx(
                ctx,
                state,
                &store_data.db_name,
                &store_data.store_name,
                &store_data.tx,
                false,
            )?;
            let entries = {
                let maps = origin.maps.borrow();
                let db = maps
                    .get_db(&origin.context, &origin.origin, &store_data.db_name)
                    .ok_or_else(|| {
                        named_error(ctx, "InvalidStateError", "The database no longer exists")
                    })?;
                let store = db.store(&store_data.store_name).ok_or_else(|| {
                    named_error(ctx, "InvalidStateError", "The object store no longer exists")
                })?;
                // Store cursors walk (key, key): the sort key
                // IS the primary key.
                let mut list: Vec<(IdbKey, IdbKey)> = store
                    .get_all(range.as_ref())
                    .into_iter()
                    .map(|(k, _)| (k.clone(), k))
                    .collect();
                apply_cursor_direction(&mut list, &direction);
                list
            };
            let req_obj = new_cursor_request(
                ctx,
                state,
                &store_data.tx,
                &store_data.db_name,
                &store_data.store_name,
                None,
                entries,
                direction,
                key_only,
            )?;
            Ok(BoaValue::from(req_obj))
        },
    );
    }

    set_method(
        &proto,
        ctx,
        state,
        "createIndex",
        3,
        move |this, args, state, ctx| {
            let store_data = this_store(this)?;
            let tx = upgrade_tx_for(state, &store_data.db_name, ctx, "createIndex")?;
            let index_name = arg_string(args, 0, ctx)?;
            let key_path = match args.get(1) {
                Some(v) => parse_key_path(v, ctx)?.ok_or_else(|| {
                    named_error(ctx, "TypeError", "createIndex requires a keyPath")
                })?,
                None => {
                    return Err(named_error(ctx, 
                        "TypeError",
                        "createIndex requires a keyPath",
                    ));
                }
            };
            let (unique, multi_entry) = match args.get(2).and_then(|v| v.as_object()) {
                Some(options) => (
                    get_bool_prop(&options, "unique", ctx).unwrap_or(false),
                    get_bool_prop(&options, "multiEntry", ctx).unwrap_or(false),
                ),
                None => (false, false),
            };
            let origin = idb_origin(ctx, state)?;
            {
                let mut maps = origin.maps.borrow_mut();
                let db = maps
                    .get_db_mut(&origin.context, &origin.origin, &store_data.db_name)
                    .ok_or_else(|| {
                        named_error(ctx, "InvalidStateError", "The database no longer exists")
                    })?;
                let store = db.store_mut(&store_data.store_name).ok_or_else(|| {
                    named_error(ctx, "InvalidStateError", "The object store no longer exists")
                })?;
                if store.index(&index_name).is_none()
                    && store.indexes.len() >= MAX_IDB_INDEXES_PER_STORE
                {
                    return Err(named_error(ctx,
                        "QuotaExceededError",
                        "Too many indexes on this object store",
                    ));
                }
                if store
                    .create_index(&index_name, key_path, unique, multi_entry)
                    .is_err()
                {
                    return Err(named_error(ctx, 
                        "ConstraintError",
                        format!("An index named \"{index_name}\" already exists"),
                    ));
                }
            }
            let index_obj = new_idb_index_object(
                ctx,
                state,
                &store_data.db_name,
                &store_data.store_name,
                &index_name,
                tx,
            )?;
            Ok(BoaValue::from(index_obj))
        },
    );

    set_method(
        &proto,
        ctx,
        state,
        "deleteIndex",
        1,
        move |this, args, state, ctx| {
            let store_data = this_store(this)?;
            let _tx = upgrade_tx_for(state, &store_data.db_name, ctx, "deleteIndex")?;
            let index_name = arg_string(args, 0, ctx)?;
            let origin = idb_origin(ctx, state)?;
            let mut maps = origin.maps.borrow_mut();
            let db = maps
                .get_db_mut(&origin.context, &origin.origin, &store_data.db_name)
                .ok_or_else(|| named_error(ctx, "InvalidStateError", "The database no longer exists"))?;
            let store = db.store_mut(&store_data.store_name).ok_or_else(|| {
                named_error(ctx, "InvalidStateError", "The object store no longer exists")
            })?;
            if !store.delete_index(&index_name) {
                return Err(named_error(ctx, 
                    "NotFoundError",
                    format!("No index named \"{index_name}\""),
                ));
            }
            Ok(BoaValue::undefined())
        },
    );

    set_method(&proto, ctx, state, "index", 1, move |this, args, state, ctx| {
        let store_data = this_store(this)?;
        let index_name = arg_string(args, 0, ctx)?;
        // NOTE (M51): `index()` does NOT require an active
        // transaction — it is a plain lookup, and the driver
        // calls it after awaiting all record reads (by then
        // the transaction may already have committed: Boa
        // drains the Promise.all continuation a full executor
        // iteration after the commit job). MDN lists
        // InvalidStateError for `index()` only when the store
        // was deleted, and NotFoundError for an unknown index;
        // the index's own request methods still check the
        // transaction. The tx is still handed to the index
        // object for those methods.
        let origin = idb_origin(ctx, state)?;
        let exists = origin
            .maps
            .borrow()
            .get_db(&origin.context, &origin.origin, &store_data.db_name)
            .and_then(|d| d.store(&store_data.store_name))
            .map_or(false, |s| s.index(&index_name).is_some());
        if !exists {
            return Err(named_error(ctx, 
                "NotFoundError",
                format!("No index named \"{index_name}\""),
            ));
        }
        let index_obj = new_idb_index_object(
            ctx,
            state,
            &store_data.db_name,
            &store_data.store_name,
            &index_name,
            store_data.tx.clone(),
        )?;
        Ok(BoaValue::from(index_obj))
    });
    Ok(proto)
}

/// The optional `count` argument of `getAll` / `getAllKeys`:
/// `undefined` -> no cap; a non-negative integer -> the cap.
fn parse_count_arg(value: Option<&BoaValue>, ctx: &mut Context) -> Result<Option<usize>, BoaError> {
    let Some(v) = value else {
        return Ok(None);
    };
    if v.is_undefined() {
        return Ok(None);
    }
    let Some(n) = v.as_number() else {
        return Err(named_error(ctx, "TypeError", "The count must be a number"));
    };
    if !n.is_finite() || n < 0.0 || n.fract() != 0.0 {
        return Err(named_error(ctx, 
            "TypeError",
            "The count must be a non-negative integer",
        ));
    }
    let _ = ctx;
    Ok(Some(n as usize))
}

// ---------------------------------------------------------------------------
// Cursor helpers
// ---------------------------------------------------------------------------

/// Parse `openCursor(query?, direction?)`.
fn parse_cursor_args(
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<(Option<IdbKeyRange>, String), BoaError> {
    let range = parse_query_arg(args.first().unwrap_or(&BoaValue::undefined()), ctx)?;
    let direction = match args.get(1) {
        None => "next".to_string(),
        Some(v) if v.is_undefined() => "next".to_string(),
        Some(v) => {
            let d = v.to_string(ctx)?.to_std_string_lossy();
            if d != "next" && d != "nextunique" && d != "prev" && d != "prevunique" {
                return Err(named_error(ctx, 
                    "TypeError",
                    "The cursor direction must be \"next\", \"nextunique\", \"prev\" or \"prevunique\"",
                ));
            }
            d
        }
    };
    Ok((range, direction))
}

/// Order a cursor's entry list per its direction. `next` is
/// the store/index order; `prev` reverses it; the `unique`
/// directions drop later entries with a duplicate sort key.
/// Entries are (sort key, primary key) pairs.
fn apply_cursor_direction(
    entries: &mut Vec<(IdbKey, IdbKey)>,
    direction: &str,
) {
    if direction == "nextunique" || direction == "prevunique" {
        let mut seen: Vec<IdbKey> = Vec::new();
        entries.retain(|(k, _)| {
            if seen.contains(k) {
                false
            } else {
                seen.push(k.clone());
                true
            }
        });
    }
    if direction == "prev" || direction == "prevunique" {
        entries.reverse();
    }
}

/// Create the cursor object + its (held) request for a
/// snapshot entry list. The cursor state holds the request's
/// `Rc` directly, so `continue()` re-arms it without a refs
/// lookup. The first entry is the cursor's initial position;
/// an empty list yields a `null` result and an exhausted
/// cursor. The cursor's `value` is read LIVE from the store
/// at access time (see the cursor proto) — the snapshot holds
/// only keys.
fn new_cursor_request(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    tx: &Rc<RefCell<IdbTxState>>,
    db_name: &str,
    store_name: &str,
    index_name: Option<String>,
    entries: Vec<(IdbKey, IdbKey)>,
    direction: String,
    key_only: bool,
) -> Result<JsObject, BoaError> {
    tx.borrow_mut().pending += 1;
    let (req_obj, req_state) = new_idb_request(
        ctx,
        state,
        IdbRequestResult::Null,
        None,
        Some(tx.clone()),
        None,
        true,
        None,
        false,
    )?;
    let req_id = req_state.borrow().id;
    let mut cursor_state = IdbCursorState {
        db_name: db_name.to_string(),
        store_name: store_name.to_string(),
        index_name,
        direction,
        entries,
        pos: 0,
        current: None,
        exhausted: false,
        request: req_state.clone(),
        key_only,
        tx: tx.clone(),
    };
    let result = if cursor_state.entries.is_empty() {
        cursor_state.exhausted = true;
        IdbRequestResult::Null
    } else {
        cursor_state.current = Some(cursor_state.entries[0].clone());
        cursor_state.pos = 1;
        IdbRequestResult::Cursor
    };
    let cursor_obj = new_idb_cursor_object(
        ctx,
        state,
        Rc::new(RefCell::new(cursor_state)),
    )?;
    req_state.borrow_mut().result = result;
    store_in_refs(
        state,
        &format!("__idb_cursor_{req_id}"),
        BoaValue::from(cursor_obj),
        ctx,
    );
    schedule_idb_completion(ctx, state, req_id);
    Ok(req_obj)
}

// ---------------------------------------------------------------------------
// `IDBCursor` prototype
// ---------------------------------------------------------------------------

fn build_idb_cursor_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = ObjectInitializer::new(ctx).build();

    let get = native_fn(ctx, "get key", 0, state, |this, _args, _state, ctx| {
        let cursor = this_cursor(this)?;
        let current = cursor.borrow().current.clone();
        match current {
            Some((k, _)) => idb_value_to_boa(&idb_key_to_value(&k), ctx),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "key", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get primaryKey", 0, state, |this, _args, _state, ctx| {
        let cursor = this_cursor(this)?;
        let current = cursor.borrow().current.clone();
        match current {
            Some((_, pk)) => idb_value_to_boa(&idb_key_to_value(&pk), ctx),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "primaryKey", Some(get), None, ctx)?;

    // The value is read LIVE from the store at access time
    // (the snapshot holds only keys), so a write through
    // another connection between `openCursor` and this read
    // shows up — as in Chrome. `openKeyCursor` reads
    // `undefined`; an unpositioned cursor reads `undefined`.
    let get = native_fn(ctx, "get value", 0, state, |this, _args, state, ctx| {
        let cursor = this_cursor(this)?;
        let (key_only, current, db_name, store_name) = {
            let borrowed = cursor.borrow();
            (
                borrowed.key_only,
                borrowed.current.clone(),
                borrowed.db_name.clone(),
                borrowed.store_name.clone(),
            )
        };
        if key_only {
            return Ok(BoaValue::undefined());
        }
        let Some((_, pk)) = current else {
            return Ok(BoaValue::undefined());
        };
        let origin = idb_origin(ctx, state)?;
        let value = origin
            .maps
            .borrow()
            .get_db(&origin.context, &origin.origin, &db_name)
            .and_then(|d| d.store(&store_name))
            .and_then(|s| s.get(&pk))
            .cloned();
        match value {
            Some(v) => idb_value_to_boa(&v, ctx),
            None => Ok(BoaValue::undefined()),
        }
    });
    define_accessor(&proto, "value", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get direction", 0, state, |this, _args, _state, _ctx| {
        let cursor = this_cursor(this)?;
        let direction = cursor.borrow().direction.clone();
        Ok(js_str(&direction))
    });
    define_accessor(&proto, "direction", Some(get), None, ctx)?;

    // The source is rebuilt from the cursor's store/index +
    // transaction (a fresh wrapper each access — the store and
    // index objects are cheap wrappers, as elsewhere).
    let get = native_fn(ctx, "get source", 0, state, |this, _args, state, ctx| {
        let cursor = this_cursor(this)?;
        let (db_name, store_name, index_name, tx) = {
            let borrowed = cursor.borrow();
            (
                borrowed.db_name.clone(),
                borrowed.store_name.clone(),
                borrowed.index_name.clone(),
                borrowed.tx.clone(),
            )
        };
        match index_name {
            Some(index) => {
                let obj = new_idb_index_object(ctx, state, &db_name, &store_name, &index, tx)?;
                Ok(BoaValue::from(obj))
            }
            None => {
                let obj = new_idb_store_object(ctx, state, &db_name, &store_name, tx)?;
                Ok(BoaValue::from(obj))
            }
        }
    });
    define_accessor(&proto, "source", Some(get), None, ctx)?;

    set_method(
        &proto,
        ctx,
        state,
        "continue",
        1,
        move |this, args, state, ctx| {
            let cursor = this_cursor(this)?;
            let req_state = cursor.borrow().request.clone();
            if !req_state.borrow().done {
                return Err(named_error(ctx, 
                    "InvalidStateError",
                    "The cursor request has not completed yet",
                ));
            }
            let (active, direction, pos, len, exhausted) = {
                let borrowed = cursor.borrow();
                let active = borrowed.tx.borrow().active;
                (
                    active,
                    borrowed.direction.clone(),
                    borrowed.pos,
                    borrowed.entries.len(),
                    borrowed.exhausted,
                )
            };
            if !active {
                return Err(named_error(ctx, 
                    "InvalidStateError",
                    "The transaction is not active",
                ));
            }
            if exhausted {
                return Err(named_error(ctx, 
                    "InvalidStateError",
                    "The cursor is exhausted",
                ));
            }
            // Advance: one step, or seek past a given key.
            // The seek key converts BEFORE the mutable borrow
            // — converting runs JS property reads, which must
            // never happen while the cursor state is borrowed.
            // `pos` is the index of the NEXT entry to return.
            let seek = match args.first().filter(|v| !v.is_undefined()) {
                None => None,
                Some(key_arg) => Some(boa_to_idb_key(key_arg, ctx)?),
            };
            let mut borrowed = cursor.borrow_mut();
            let next_pos = match seek {
                None => pos,
                Some(key) => {
                    let forward = direction == "next" || direction == "nextunique";
                    let mut found = len;
                    for i in pos..len {
                        let ord = borrowed.entries[i].0.cmp(&key);
                        if (forward && ord == std::cmp::Ordering::Greater)
                            || (!forward && ord == std::cmp::Ordering::Less)
                        {
                            found = i;
                            break;
                        }
                    }
                    found
                }
            };
            if next_pos >= len {
                borrowed.current = None;
                borrowed.exhausted = true;
                borrowed.pos = len;
            } else {
                borrowed.current = Some(borrowed.entries[next_pos].clone());
                borrowed.pos = next_pos + 1;
            }
            let positioned = borrowed.current.is_some();
            drop(borrowed);
            let mut req = req_state.borrow_mut();
            req.done = false;
            req.result = if positioned {
                IdbRequestResult::Cursor
            } else {
                IdbRequestResult::Null
            };
            req.error = None;
            let req_id = req.id;
            drop(req);
            schedule_idb_completion(ctx, state, req_id);
            Ok(BoaValue::undefined())
        },
    );
    Ok(proto)
}

// ---------------------------------------------------------------------------
// `IDBIndex` prototype
// ---------------------------------------------------------------------------

fn build_idb_index_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = ObjectInitializer::new(ctx).build();

    let get = native_fn(ctx, "get name", 0, state, |this, _args, _state, _ctx| {
        let index = this_index(this)?;
        Ok(js_str(&index.index_name))
    });
    define_accessor(&proto, "name", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get objectStore", 0, state, |this, args, state, ctx| {
        let index = this_index(this)?;
        let store_obj = new_idb_store_object(
            ctx,
            state,
            &index.db_name,
            &index.store_name,
            index.tx.clone(),
        )?;
        let _ = args;
        Ok(BoaValue::from(store_obj))
    });
    define_accessor(&proto, "objectStore", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get keyPath", 0, state, |this, _args, state, ctx| {
        let index = this_index(this)?;
        let origin = idb_origin(ctx, state)?;
        let kp = origin
            .maps
            .borrow()
            .get_db(&origin.context, &origin.origin, &index.db_name)
            .and_then(|d| d.store(&index.store_name))
            .and_then(|s| s.index(&index.index_name))
            .map(|i| i.key_path.clone());
        Ok(match kp {
            Some(p) => key_path_to_boa(&Some(p), ctx),
            None => BoaValue::null(),
        })
    });
    define_accessor(&proto, "keyPath", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get multiEntry", 0, state, |this, _args, state, ctx| {
        let index = this_index(this)?;
        let origin = idb_origin(ctx, state)?;
        let multi = origin
            .maps
            .borrow()
            .get_db(&origin.context, &origin.origin, &index.db_name)
            .and_then(|d| d.store(&index.store_name))
            .and_then(|s| s.index(&index.index_name))
            .map(|i| i.multi_entry)
            .unwrap_or(false);
        Ok(BoaValue::from(multi))
    });
    define_accessor(&proto, "multiEntry", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get unique", 0, state, |this, _args, state, ctx| {
        let index = this_index(this)?;
        let origin = idb_origin(ctx, state)?;
        let unique = origin
            .maps
            .borrow()
            .get_db(&origin.context, &origin.origin, &index.db_name)
            .and_then(|d| d.store(&index.store_name))
            .and_then(|s| s.index(&index.index_name))
            .map(|i| i.unique)
            .unwrap_or(false);
        Ok(BoaValue::from(unique))
    });
    define_accessor(&proto, "unique", Some(get), None, ctx)?;

    /// Resolve an index's store + index entry (read-only).
    /// Returns the origin handle for the caller to borrow maps.
    fn index_lookup(
        ctx: &mut Context,
        state: &Rc<RefCell<HostState>>,
        index: &IdbIndexData,
        write: bool,
    ) -> Result<(IdbOrigin, IdbIndex), BoaError> {
        let origin = check_store_tx(
            ctx,
            state,
            &index.db_name,
            &index.store_name,
            &index.tx,
            write,
        )?;
        let entry = origin
            .maps
            .borrow()
            .get_db(&origin.context, &origin.origin, &index.db_name)
            .and_then(|d| d.store(&index.store_name))
            .and_then(|s| s.index(&index.index_name))
            .cloned()
            .ok_or_else(|| named_error(ctx, "InvalidStateError", "The index no longer exists"))?;
        Ok((origin, entry))
    }

    set_method(&proto, ctx, state, "get", 1, move |this, args, state, ctx| {
        let index_data = this_index(this)?;
        let Some(query_arg) = args.first() else {
            return Err(named_error(ctx, "TypeError", "get requires a key"));
        };
        let range = parse_query_arg(query_arg, ctx)?;
        let (origin, entry) = index_lookup(ctx, state, &index_data, false)?;
        let source_key = source_key_for(state, this, ctx);
        let result = {
            let maps = origin.maps.borrow();
            let db = maps
                .get_db(&origin.context, &origin.origin, &index_data.db_name)
                .ok_or_else(|| named_error(ctx, "InvalidStateError", "The database no longer exists"))?;
            let store = db.store(&index_data.store_name).ok_or_else(|| {
                named_error(ctx, "InvalidStateError", "The object store no longer exists")
            })?;
            match store.index_get_all(&entry, range.as_ref()).into_iter().next() {
                Some((_, v)) => IdbRequestResult::Value(v),
                None => IdbRequestResult::Undefined,
            }
        };
        let req_obj = store_request(ctx, state, &index_data.tx, result, None, Some(source_key))?;
        Ok(BoaValue::from(req_obj))
    });

    set_method(
        &proto,
        ctx,
        state,
        "getAll",
        2,
        move |this, args, state, ctx| {
            let index_data = this_index(this)?;
            let range = parse_query_arg(args.first().unwrap_or(&BoaValue::undefined()), ctx)?;
            let count = parse_count_arg(args.get(1), ctx)?;
            let (origin, entry) = index_lookup(ctx, state, &index_data, false)?;
            let source_key = source_key_for(state, this, ctx);
            let result = {
                let maps = origin.maps.borrow();
                let db = maps
                    .get_db(&origin.context, &origin.origin, &index_data.db_name)
                    .ok_or_else(|| {
                        named_error(ctx, "InvalidStateError", "The database no longer exists")
                    })?;
                let store = db.store(&index_data.store_name).ok_or_else(|| {
                    named_error(ctx, "InvalidStateError", "The object store no longer exists")
                })?;
                let mut all = store.index_get_all(&entry, range.as_ref());
                if let Some(n) = count {
                    all.truncate(n);
                }
                IdbRequestResult::Value(IdbValue::Array(
                    all.into_iter().map(|(_, v)| v).collect(),
                ))
            };
            let req_obj =
                store_request(ctx, state, &index_data.tx, result, None, Some(source_key))?;
            Ok(BoaValue::from(req_obj))
        },
    );

    set_method(
        &proto,
        ctx,
        state,
        "getAllKeys",
        2,
        move |this, args, state, ctx| {
            let index_data = this_index(this)?;
            let range = parse_query_arg(args.first().unwrap_or(&BoaValue::undefined()), ctx)?;
            let count = parse_count_arg(args.get(1), ctx)?;
            let (origin, entry) = index_lookup(ctx, state, &index_data, false)?;
            let source_key = source_key_for(state, this, ctx);
            let result = {
                let maps = origin.maps.borrow();
                let db = maps
                    .get_db(&origin.context, &origin.origin, &index_data.db_name)
                    .ok_or_else(|| {
                        named_error(ctx, "InvalidStateError", "The database no longer exists")
                    })?;
                let store = db.store(&index_data.store_name).ok_or_else(|| {
                    named_error(ctx, "InvalidStateError", "The object store no longer exists")
                })?;
                let mut all = store.index_get_all_keys(&entry, range.as_ref());
                if let Some(n) = count {
                    all.truncate(n);
                }
                IdbRequestResult::Value(IdbValue::Array(
                    all.into_iter().map(|k| idb_key_to_value(&k)).collect(),
                ))
            };
            let req_obj =
                store_request(ctx, state, &index_data.tx, result, None, Some(source_key))?;
            Ok(BoaValue::from(req_obj))
        },
    );

    set_method(&proto, ctx, state, "count", 1, move |this, args, state, ctx| {
        let index_data = this_index(this)?;
        let range = parse_query_arg(args.first().unwrap_or(&BoaValue::undefined()), ctx)?;
        let (origin, entry) = index_lookup(ctx, state, &index_data, false)?;
        let source_key = source_key_for(state, this, ctx);
        let result = {
            let maps = origin.maps.borrow();
            let db = maps
                .get_db(&origin.context, &origin.origin, &index_data.db_name)
                .ok_or_else(|| named_error(ctx, "InvalidStateError", "The database no longer exists"))?;
            let store = db.store(&index_data.store_name).ok_or_else(|| {
                named_error(ctx, "InvalidStateError", "The object store no longer exists")
            })?;
            IdbRequestResult::Value(IdbValue::Number(
                store.index_count(&entry, range.as_ref()) as f64,
            ))
        };
        let req_obj = store_request(ctx, state, &index_data.tx, result, None, Some(source_key))?;
        Ok(BoaValue::from(req_obj))
    });

    set_method(
        &proto,
        ctx,
        state,
        "openCursor",
        2,
        move |this, args, state, ctx| {
            let index_data = this_index(this)?;
            let (range, direction) = parse_cursor_args(args, ctx)?;
            let (origin, entry) = index_lookup(ctx, state, &index_data, false)?;
            let entries = {
                let maps = origin.maps.borrow();
                let db = maps
                    .get_db(&origin.context, &origin.origin, &index_data.db_name)
                    .ok_or_else(|| {
                        named_error(ctx, "InvalidStateError", "The database no longer exists")
                    })?;
                let store = db.store(&index_data.store_name).ok_or_else(|| {
                    named_error(ctx, "InvalidStateError", "The object store no longer exists")
                })?;
                let mut list: Vec<(IdbKey, IdbKey)> = store
                    .index_entries_all(&entry, range.as_ref())
                    .into_iter()
                    .map(|(ik, pk, _)| (ik, pk))
                    .collect();
                apply_cursor_direction(&mut list, &direction);
                list
            };
            let req_obj = new_cursor_request(
                ctx,
                state,
                &index_data.tx,
                &index_data.db_name,
                &index_data.store_name,
                Some(index_data.index_name.clone()),
                entries,
                direction,
                false,
            )?;
            Ok(BoaValue::from(req_obj))
        },
    );

    set_method(
        &proto,
        ctx,
        state,
        "openKeyCursor",
        2,
        move |this, args, state, ctx| {
            let index_data = this_index(this)?;
            let (range, direction) = parse_cursor_args(args, ctx)?;
            let (origin, entry) = index_lookup(ctx, state, &index_data, false)?;
            let entries = {
                let maps = origin.maps.borrow();
                let db = maps
                    .get_db(&origin.context, &origin.origin, &index_data.db_name)
                    .ok_or_else(|| {
                        named_error(ctx, "InvalidStateError", "The database no longer exists")
                    })?;
                let store = db.store(&index_data.store_name).ok_or_else(|| {
                    named_error(ctx, "InvalidStateError", "The object store no longer exists")
                })?;
                // A key cursor walks the same (index key,
                // primary key) pairs; `key_only` makes
                // `cursor.value` read `undefined`.
                let mut list: Vec<(IdbKey, IdbKey)> = store
                    .index_entries_all(&entry, range.as_ref())
                    .into_iter()
                    .map(|(ik, pk, _)| (ik, pk))
                    .collect();
                apply_cursor_direction(&mut list, &direction);
                list
            };
            let req_obj = new_cursor_request(
                ctx,
                state,
                &index_data.tx,
                &index_data.db_name,
                &index_data.store_name,
                Some(index_data.index_name.clone()),
                entries,
                direction,
                true,
            )?;
            Ok(BoaValue::from(req_obj))
        },
    );
    Ok(proto)
}

// ---------------------------------------------------------------------------
// `IDBKeyRange` — global constructor object (static methods) + proto
// ---------------------------------------------------------------------------

fn build_idb_keyrange_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = ObjectInitializer::new(ctx).build();
    let get = native_fn(ctx, "get lower", 0, state, |this, _args, _state, ctx| {
        let range = this_range(this)?;
        match &range.lower {
            Some((k, _)) => idb_value_to_boa(&idb_key_to_value(k), ctx),
            None => Ok(BoaValue::undefined()),
        }
    });
    define_accessor(&proto, "lower", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get upper", 0, state, |this, _args, _state, ctx| {
        let range = this_range(this)?;
        match &range.upper {
            Some((k, _)) => idb_value_to_boa(&idb_key_to_value(k), ctx),
            None => Ok(BoaValue::undefined()),
        }
    });
    define_accessor(&proto, "upper", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get lowerOpen", 0, state, |this, _args, _state, _ctx| {
        let range = this_range(this)?;
        Ok(BoaValue::from(range.lower.map(|(_, open)| open).unwrap_or(false)))
    });
    define_accessor(&proto, "lowerOpen", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get upperOpen", 0, state, |this, _args, _state, _ctx| {
        let range = this_range(this)?;
        Ok(BoaValue::from(range.upper.map(|(_, open)| open).unwrap_or(false)))
    });
    define_accessor(&proto, "upperOpen", Some(get), None, ctx)?;
    // M242: IDBKeyRange.prototype.includes(key).
    set_method(&proto, ctx, state, "includes", 1, |this, args, _state, ctx| {
        let range = this_range(this)?;
        let Some(key_arg) = args.first() else {
            return Err(named_error(ctx, "TypeError", "includes requires a key"));
        };
        let key = boa_to_idb_key(key_arg, ctx)?;
        Ok(BoaValue::from(range.contains(&key)))
    });
    Ok(proto)
}

fn build_idb_keyrange_ctor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    proto: &JsObject,
) -> Result<JsObject, JsError> {
    // M242: a real interface object (function, illegal
    // constructor) carrying the statics — was a plain
    // object, so `typeof IDBKeyRange` read "object" and
    // instances had no constructor chain.
    let ctor_fn = build_abstract_constructor(ctx, state, "IDBKeyRange", proto)?;
    let ctor = BoaValue::from(ctor_fn)
        .as_object()
        .expect("interface object is an object");
    set_method(&ctor, ctx, state, "only", 1, move |_this, args, _state, ctx| {
        let Some(key_arg) = args.first() else {
            return Err(named_error(ctx, "TypeError", "only requires a key"));
        };
        let key = boa_to_idb_key(key_arg, ctx)?;
        let obj = new_idb_range_object(ctx, _state, IdbKeyRange::only(key))?;
        Ok(BoaValue::from(obj))
    });
    set_method(
        &ctor,
        ctx,
        state,
        "lowerBound",
        2,
        move |_this, args, _state, ctx| {
            let Some(key_arg) = args.first() else {
                return Err(named_error(ctx, "TypeError", "lowerBound requires a key"));
            };
            let key = boa_to_idb_key(key_arg, ctx)?;
            let open = args
                .get(1)
                .map(|v| v.to_boolean())
                .unwrap_or(false);
            let obj = new_idb_range_object(ctx, _state, IdbKeyRange::lower_bound(key, open))?;
            Ok(BoaValue::from(obj))
        },
    );
    set_method(
        &ctor,
        ctx,
        state,
        "upperBound",
        2,
        move |_this, args, _state, ctx| {
            let Some(key_arg) = args.first() else {
                return Err(named_error(ctx, "TypeError", "upperBound requires a key"));
            };
            let key = boa_to_idb_key(key_arg, ctx)?;
            let open = args
                .get(1)
                .map(|v| v.to_boolean())
                .unwrap_or(false);
            let obj = new_idb_range_object(ctx, _state, IdbKeyRange::upper_bound(key, open))?;
            Ok(BoaValue::from(obj))
        },
    );
    set_method(&ctor, ctx, state, "bound", 4, move |_this, args, _state, ctx| {
        let Some(lower_arg) = args.first() else {
            return Err(named_error(ctx, "TypeError", "bound requires a lower key"));
        };
        let Some(upper_arg) = args.get(1) else {
            return Err(named_error(ctx, "TypeError", "bound requires an upper key"));
        };
        let lower = boa_to_idb_key(lower_arg, ctx)?;
        let upper = boa_to_idb_key(upper_arg, ctx)?;
        let lower_open = args.get(2).map(|v| v.to_boolean()).unwrap_or(false);
        let upper_open = args.get(3).map(|v| v.to_boolean()).unwrap_or(false);
        let obj = new_idb_range_object(
            ctx,
            _state,
            IdbKeyRange::bound(lower, upper, lower_open, upper_open),
        )?;
        Ok(BoaValue::from(obj))
    });
    Ok(ctor)
}

// ---------------------------------------------------------------------------
// Install
// ---------------------------------------------------------------------------

/// Install `indexedDB` (accessor — the getter resolves the
/// hook + origin on every access, so an opaque origin throws
/// instead of returning a factory) and `IDBKeyRange` on the
/// global object. Called from `install_globals` for every
/// tab runtime; the factory object itself is inert — every
/// method re-resolves the origin, so one install serves all
/// origins of the realm.
pub(crate) fn install_indexed_db(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // M242: registry chains — request/database/transaction
    // : EventTarget, open request : request, cursor with
    // value : cursor, version-change event : Event; every
    // IDB* interface object lands on the global (illegal
    // constructors, IDBKeyRange statics, the one
    // constructible IDBVersionChangeEvent).
    let event_target_proto =
        crate::navigator_window_bindings::event_target_proto(ctx, state)?;
    let request_proto = build_idb_request_proto(ctx, state, &event_target_proto)?;
    let open_request_proto =
        JsObject::from_proto_and_data(Some(request_proto.clone()), ());
    let db_proto = build_idb_db_proto(ctx, state, &event_target_proto)?;
    let tx_proto = build_idb_tx_proto(ctx, state, &event_target_proto)?;
    let store_proto = build_idb_store_proto(ctx, state)?;
    let index_proto = build_idb_index_proto(ctx, state)?;
    let cursor_proto = build_idb_cursor_proto(ctx, state)?;
    let cursor_with_value_proto =
        JsObject::from_proto_and_data(Some(cursor_proto.clone()), ());
    let keyrange_proto = build_idb_keyrange_proto(ctx, state)?;
    let factory_proto = ObjectInitializer::new(ctx).build();
    let event_proto = get_from_refs(state, "__event_proto", ctx)
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| ObjectInitializer::new(ctx).build());
    let version_change_proto =
        JsObject::from_proto_and_data(Some(event_proto), ());
    for (prop, key, default_null) in [
        ("oldVersion", "__oldVersion", false),
        ("newVersion", "__newVersion", true),
    ] {
        let get = native_fn(
            ctx,
            &format!("get {prop}"),
            0,
            state,
            move |this, _args, _state, ctx| {
                let Some(obj) = this.as_object() else {
                    return Err(type_error(
                        "getter called on a non-IDBVersionChangeEvent object",
                    ));
                };
                // Brand: only objects carrying the hidden
                // version slots (ctor/dispatch minted).
                match obj.get(JsString::from(key), ctx) {
                    Ok(v) if !v.is_undefined() => Ok(v),
                    _ if default_null => Ok(BoaValue::null()),
                    _ => Ok(BoaValue::from(0.0)),
                }
            },
        );
        define_accessor(&version_change_proto, prop, Some(get), None, ctx)?;
    }
    for (key, proto) in [
        ("__idb_request_proto", &request_proto),
        ("__idb_open_request_proto", &open_request_proto),
        ("__idb_db_proto", &db_proto),
        ("__idb_tx_proto", &tx_proto),
        ("__idb_store_proto", &store_proto),
        ("__idb_index_proto", &index_proto),
        ("__idb_cursor_proto", &cursor_proto),
        ("__idb_cursor_with_value_proto", &cursor_with_value_proto),
        ("__idb_keyrange_proto", &keyrange_proto),
        ("__idb_factory_proto", &factory_proto),
        ("__idb_version_change_proto", &version_change_proto),
    ] {
        store_in_refs(state, key, BoaValue::from(proto.clone()), ctx);
    }
    let factory = build_idb_factory(ctx, state, &factory_proto)?;
    store_in_refs(state, "__idb_factory", BoaValue::from(factory), ctx);
    // Illegal-constructor interface objects.
    for (name, proto) in [
        ("IDBFactory", &factory_proto),
        ("IDBRequest", &request_proto),
        ("IDBOpenDBRequest", &open_request_proto),
        ("IDBDatabase", &db_proto),
        ("IDBTransaction", &tx_proto),
        ("IDBObjectStore", &store_proto),
        ("IDBIndex", &index_proto),
        ("IDBCursor", &cursor_proto),
        ("IDBCursorWithValue", &cursor_with_value_proto),
    ] {
        let ctor = build_abstract_constructor(ctx, state, name, proto)?;
        crate::interface_registry::define_interface_global(
            ctx,
            name,
            BoaValue::from(ctor),
        )?;
    }
    let keyrange = build_idb_keyrange_ctor(ctx, state, &keyrange_proto)?;
    crate::interface_registry::define_interface_global(
        ctx,
        "IDBKeyRange",
        BoaValue::from(keyrange),
    )?;
    // IDBVersionChangeEvent: the one constructible IDB
    // interface. Init dict {oldVersion = 0, newVersion =
    // null} over EventInit.
    let native = make_native(state, |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "Failed to construct 'IDBVersionChangeEvent': Please use the 'new' operator.",
            ));
        }
        if args.is_empty() {
            return Err(type_error(
                "IDBVersionChangeEvent constructor requires a type argument",
            ));
        }
        let event_type = arg_string(args, 0, ctx)?;
        let (bubbles, cancelable, composed) = parse_event_init(args.get(1), ctx);
        let (mut old_version, mut new_version) = (BoaValue::from(0.0), BoaValue::null());
        if let Some(init) = args.get(1).and_then(|v| v.as_object()) {
            if let Ok(v) = init.get(js_string!("oldVersion"), ctx) {
                if !v.is_undefined() {
                    old_version = v;
                }
            }
            if let Ok(v) = init.get(js_string!("newVersion"), ctx) {
                if !v.is_undefined() {
                    new_version = v;
                }
            }
        }
        let proto = get_from_refs(state, "__idb_version_change_proto", ctx)
            .and_then(|v| v.as_object())
            .ok_or_else(|| type_error("IDBVersionChangeEvent prototype not installed"))?;
        let event_state = Rc::new(RefCell::new(EventState::new(
            event_type, bubbles, cancelable, composed,
        )));
        let obj = wrap_event_with_proto(event_state, &proto, ctx);
        let _ = define_data(&obj, "__oldVersion", old_version, true, false, true, ctx);
        let _ = define_data(&obj, "__newVersion", new_version, true, false, true, ctx);
        Ok(BoaValue::from(obj))
    });
    let ctor = boa_engine::object::FunctionObjectBuilder::new(ctx.realm(), native)
        .name("IDBVersionChangeEvent")
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        crate::interface_registry::wire_interface(
            ctx,
            "IDBVersionChangeEvent",
            &version_change_proto,
            &ctor_obj,
        )?;
    }
    crate::interface_registry::define_interface_global(
        ctx,
        "IDBVersionChangeEvent",
        BoaValue::from(ctor),
    )?;
    let global = ctx.global_object();
    let get = native_fn(ctx, "get indexedDB", 0, state, |_this, _args, state, ctx| {
        idb_factory(state, ctx)
    });
    define_accessor(&global, "indexedDB", Some(get), None, ctx)?;
    Ok(())
}
