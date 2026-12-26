//! File System Access pickers (M226 `showOpenFilePicker`,
//! M229 `showSaveFilePicker` + `showDirectoryPicker` +
//! `createWritable`): the pickers ride the existing
//! file-chooser interception — an internal detached
//! `<input type=file>` is clicked, which queues the same
//! chooser request automation already intercepts (CDP
//! `Page.fileChooserOpened`, BiDi `input.fileDialogOpened`).
//! Accept resolves with handles over the real selected
//! paths; dismissal (empty selection via automation) fires
//! `cancel` on the input and rejects with `AbortError`.
//!
//! The on-disk path behind a handle never reaches page JS
//! as a string: handle paths live in a realm-private
//! `WeakMap` stored in `__veyra_refs`. `createWritable`
//! buffers in memory and writes the real file on `close()`;
//! `showDirectoryPicker` sets `webkitdirectory` on the
//! internal input, automation expands the chosen directory
//! to its files (each keeping its real path), and the root
//! is reconstructed as their common prefix — entries are
//! then listed live from disk. Known automation-seam
//! limits: a save target must already exist for the
//! chooser accept to name it (Playwright/Puppeteer stat the
//! path client-side), and an empty directory expands to
//! zero files, which reads as a dismissal.
//!
//! M244: this surface was a 17.7 KB embedded JS factory
//! (`PICKER_JS`) parsed+compiled by Boa on EVERY realm
//! creation — profiled at ~45 ms of the ~85 ms debug
//! install, the single largest install cost by far. It is
//! now native Rust bindings with the same observable shape
//! (class descriptors, own-property layout, async methods
//! as resolved/rejected promises, enumerable globals from
//! the old `globalThis.X =` assignments).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use boa_engine::object::builtins::{JsArray, JsFunction};
use boa_engine::object::{FunctionObjectBuilder, ObjectInitializer};
use boa_engine::property::PropertyDescriptor;
use boa_engine::{js_string, Context, JsObject, JsValue as BoaValue};

use crate::bindings::{
    called_with_new, cached_js_string, define_accessor_full, define_data, deferred_promise,
    get_from_refs, js_str, make_native, named_error, native_fn, promise_reject, promise_resolve,
    reject_deferred, resolve_deferred, store_in_refs, throw_named, type_error,
};
use crate::blob_bindings::{blob_of, file_list_of, make_file_object, typed_array_bytes};
use crate::runtime::{HostState, JsError, SelectedFile};

type NativeResult = Result<BoaValue, boa_engine::JsError>;

fn mime_guess(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "txt" => "text/plain",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "xml" => "text/xml",
        "csv" => "text/csv",
        "md" => "text/markdown",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        _ => "",
    }
}

/// Wrap an async-method body: sync throw becomes a rejected
/// promise, value becomes resolved (JS `async fn` shape).
fn async_result(ctx: &mut Context, result: NativeResult) -> NativeResult {
    match result {
        Ok(value) => promise_resolve(ctx, value),
        Err(err) => {
            let reason = err.into_opaque(ctx)?;
            promise_reject(ctx, reason)
        }
    }
}

fn get_prop(obj: &JsObject, name: &str, ctx: &mut Context) -> NativeResult {
    obj.get(cached_js_string(name), ctx)
}

fn set_prop(obj: &JsObject, name: &str, value: BoaValue, ctx: &mut Context) {
    let _ = obj.set(cached_js_string(name), value, false, ctx);
}

fn this_obj(this: &BoaValue) -> Option<JsObject> {
    this.as_object()
}

/// The realm-private path WeakMap (refs-rooted).
fn paths_map(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, boa_engine::JsError> {
    if let Some(map) = get_from_refs(state, "__fs_paths", ctx).and_then(|v| v.as_object()) {
        return Ok(map);
    }
    let ctor = ctx
        .global_object()
        .get(js_string!("WeakMap"), ctx)?
        .as_object()
        .and_then(JsFunction::from_object)
        .ok_or_else(|| type_error("WeakMap not available"))?;
    let map = ctor.construct(&[], None, ctx)?;
    store_in_refs(state, "__fs_paths", BoaValue::from(map.clone()), ctx);
    Ok(map)
}

fn path_get(
    handle: &BoaValue,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Option<String> {
    let map = paths_map(ctx, state).ok()?;
    let get = get_prop(&map, "get", ctx)
        .ok()?
        .as_object()
        .and_then(JsFunction::from_object)?;
    let value = get.call(&BoaValue::from(map), &[handle.clone()], ctx).ok()?;
    value.as_string().map(|s| s.to_std_string_lossy())
}

fn path_set(
    handle: &JsObject,
    path: &str,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    if let Ok(map) = paths_map(ctx, state) {
        if let Ok(set) = get_prop(&map, "set", ctx) {
            if let Some(set) = set.as_object().and_then(JsFunction::from_object) {
                let _ = set.call(
                    &BoaValue::from(map),
                    &[BoaValue::from(handle.clone()), js_str(path)],
                    ctx,
                );
            }
        }
    }
}

fn proto_from_refs(
    state: &Rc<RefCell<HostState>>,
    key: &str,
    ctx: &mut Context,
) -> Result<JsObject, boa_engine::JsError> {
    get_from_refs(state, key, ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("file system prototype not installed"))
}

fn new_with_proto(proto: JsObject, ctx: &mut Context) -> JsObject {
    ObjectInitializer::with_native_data_and_proto((), proto, ctx).build()
}

fn make_file_handle(
    file: Option<BoaValue>,
    path: Option<&str>,
    name: &str,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> NativeResult {
    let proto = proto_from_refs(state, "__fs_file_handle_proto", ctx)?;
    let obj = new_with_proto(proto, ctx);
    set_prop(&obj, "_kind", js_str("file"), ctx);
    set_prop(&obj, "_name", js_str(name), ctx);
    set_prop(&obj, "_file", file.unwrap_or_else(BoaValue::null), ctx);
    if let Some(path) = path {
        path_set(&obj, path, ctx, state);
    }
    Ok(BoaValue::from(obj))
}

fn make_dir_handle(
    name: &str,
    path: &str,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> NativeResult {
    let proto = proto_from_refs(state, "__fs_dir_handle_proto", ctx)?;
    let obj = new_with_proto(proto, ctx);
    set_prop(&obj, "_kind", js_str("directory"), ctx);
    set_prop(&obj, "_name", js_str(name), ctx);
    path_set(&obj, path, ctx, state);
    Ok(BoaValue::from(obj))
}

fn check_name(name: &BoaValue, ctx: &mut Context) -> Result<String, boa_engine::JsError> {
    let name = name.to_string(ctx)?.to_std_string_lossy();
    if name.is_empty() || name == "." || name == ".." || name.contains('/') || name.contains('\\')
    {
        return Err(type_error("Name is not allowed."));
    }
    Ok(name)
}

fn join_path(dir: &str, name: &str) -> String {
    std::path::Path::new(dir)
        .join(name)
        .to_string_lossy()
        .into_owned()
}

fn entries_of(
    this: &BoaValue,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<Vec<(String, BoaValue)>, boa_engine::JsError> {
    let dir = path_get(this, ctx, state).unwrap_or_default();
    let raw = std::fs::read_dir(&dir).map_err(|e| {
        throw_named(ctx, "NotFoundError", &format!("{dir}: {e}"))
    })?;
    let mut entries: Vec<(String, &'static str)> = Vec::new();
    for entry in raw {
        let entry = entry
            .map_err(|e| throw_named(ctx, "NotFoundError", &format!("{dir}: {e}")))?;
        let kind = match entry.file_type() {
            Ok(ft) if ft.is_dir() => "directory",
            Ok(ft) if ft.is_file() => "file",
            _ => continue,
        };
        entries.push((entry.file_name().to_string_lossy().into_owned(), kind));
    }
    entries.sort();
    let mut out = Vec::new();
    for (name, kind) in entries {
        let child = join_path(&dir, &name);
        let handle = if kind == "directory" {
            make_dir_handle(&name, &child, ctx, state)?
        } else {
            make_file_handle(None, Some(&child), &name, ctx, state)?
        };
        out.push((name, handle));
    }
    Ok(out)
}

/// `asyncIterable(items)`: object whose Symbol.asyncIterator
/// returns an iterator over a snapshot array kept in refs.
fn async_iterable(
    items: Vec<BoaValue>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> NativeResult {
    let id = crate::bindings::next_ref_id(state);
    let array = JsArray::from_iter(items, ctx);
    store_in_refs(
        state,
        &format!("__fs_iter_items_{id}"),
        BoaValue::from(array),
        ctx,
    );
    store_in_refs(state, &format!("__fs_iter_index_{id}"), BoaValue::from(0), ctx);
    let obj = ObjectInitializer::new(ctx).build();
    let next = native_fn(ctx, "next", 0, state, move |_this, _args, state, ctx| {
        let items = get_from_refs(state, &format!("__fs_iter_items_{id}"), ctx)
            .and_then(|v| v.as_object());
        let index = get_from_refs(state, &format!("__fs_iter_index_{id}"), ctx)
            .and_then(|v| v.as_number())
            .unwrap_or(0.0) as usize;
        let result = ObjectInitializer::new(ctx).build();
        let (value, done) = match items {
            Some(items) => {
                let len = get_prop(&items, "length", ctx)?
                    .as_number()
                    .unwrap_or(0.0) as usize;
                if index < len {
                    store_in_refs(
                        state,
                        &format!("__fs_iter_index_{id}"),
                        BoaValue::from((index + 1) as i32),
                        ctx,
                    );
                    (items.get(index as u32, ctx)?, false)
                } else {
                    (BoaValue::undefined(), true)
                }
            }
            None => (BoaValue::undefined(), true),
        };
        set_prop(&result, "value", value, ctx);
        set_prop(&result, "done", BoaValue::from(done), ctx);
        async_result(ctx, Ok(BoaValue::from(result)))
    });
    let iterator = ObjectInitializer::new(ctx).build();
    define_method(&iterator, "next", next, ctx);
    store_in_refs(
        state,
        &format!("__fs_iter_obj_{id}"),
        BoaValue::from(iterator),
        ctx,
    );
    let iter_fn = native_fn(ctx, "[Symbol.asyncIterator]", 0, state, move |_this, _args, state, ctx| {
        Ok(get_from_refs(state, &format!("__fs_iter_obj_{id}"), ctx)
            .unwrap_or_else(BoaValue::undefined))
    });
    let desc = PropertyDescriptor::builder()
        .value(BoaValue::from(iter_fn))
        .writable(true)
        .enumerable(false)
        .configurable(true)
        .build();
    obj.insert_property(boa_engine::JsSymbol::async_iterator(), desc);
    Ok(BoaValue::from(obj))
}

/// Class-method shape: writable, non-enumerable, configurable.
fn define_method(obj: &JsObject, name: &str, func: JsFunction, _ctx: &mut Context) {
    let desc = PropertyDescriptor::builder()
        .value(BoaValue::from(func))
        .writable(true)
        .enumerable(false)
        .configurable(true)
        .build();
    obj.insert_property(cached_js_string(name), desc);
}

fn method<F>(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &str,
    length: usize,
    f: F,
) where
    F: Fn(&BoaValue, &[BoaValue], &Rc<RefCell<HostState>>, &mut Context) -> NativeResult
        + 'static,
{
    let func = native_fn(ctx, name, length, state, f);
    define_method(proto, name, func, ctx);
}

fn getter<F>(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &str,
    f: F,
) -> Result<(), JsError>
where
    F: Fn(&BoaValue, &[BoaValue], &Rc<RefCell<HostState>>, &mut Context) -> NativeResult
        + 'static,
{
    let get = native_fn(ctx, &format!("get {name}"), 0, state, f);
    define_accessor_full(proto, name, Some(get), None, false, true, ctx)
}

/// Build one class-shaped constructor + prototype pair.
/// Returns (ctor, proto). `parent` chains both the proto
/// and the constructor (class extends shape).
fn build_class<F>(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &str,
    length: usize,
    parent: Option<&(JsFunction, JsObject)>,
    refs_key: &'static str,
    construct: F,
) -> Result<(JsFunction, JsObject), JsError>
where
    F: Fn(&BoaValue, &[BoaValue], &Rc<RefCell<HostState>>, &mut Context) -> NativeResult
        + 'static,
{
    let proto_parent = parent.map(|(_, p)| p.clone());
    let proto = match proto_parent {
        Some(parent_proto) => {
            ObjectInitializer::with_native_data_and_proto((), parent_proto, ctx).build()
        }
        None => ObjectInitializer::new(ctx).build(),
    };
    store_in_refs(state, refs_key, BoaValue::from(proto.clone()), ctx);
    let class_name = name.to_string();
    let native = make_native(state, move |this, args, state, ctx| {
        if !called_with_new(this, ctx) {
            return Err(type_error(format!(
                "Class constructor {class_name} cannot be invoked without 'new'"
            )));
        }
        // Boa native-constructor `this` is a function object
        // without `ctor.prototype`; build the instance fresh
        // on the class prototype, the shape every other
        // constructible native in the engine uses. Subclass
        // `super()` loses the subclass proto — same limit as
        // those ctors.
        let proto = get_from_refs(state, refs_key, ctx)
            .and_then(|v| v.as_object())
            .ok_or_else(|| type_error("file system prototype not installed"))?;
        let instance = BoaValue::from(new_with_proto(proto, ctx));
        construct(&instance, args, state, ctx)
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name(cached_js_string(name))
        .length(length)
        .constructor(true)
        .build();
    let ctor_obj = BoaValue::from(ctor.clone())
        .as_object()
        .ok_or_else(|| JsError::new("constructor is not an object"))?;
    if let Some((parent_ctor, _)) = parent {
        if let Some(parent_obj) = BoaValue::from(parent_ctor.clone()).as_object() {
            ctor_obj.set_prototype(Some(parent_obj));
        }
    }
    define_data(
        &ctor_obj,
        "prototype",
        BoaValue::from(proto.clone()),
        false,
        false,
        false,
        ctx,
    )?;
    define_data(
        &proto,
        "constructor",
        BoaValue::from(ctor.clone()),
        true,
        false,
        true,
        ctx,
    )?;
    Ok((ctor, proto))
}

fn define_global(
    ctx: &mut Context,
    name: &str,
    value: BoaValue,
) -> Result<(), JsError> {
    // The old glue used `globalThis.X = ...`: writable,
    // enumerable, configurable.
    let global = ctx.global_object();
    define_data(&global, name, value, true, true, true, ctx)
}

fn assert_open(this: &BoaValue, ctx: &mut Context) -> Result<JsObject, boa_engine::JsError> {
    let obj = this_obj(this).ok_or_else(|| type_error("not a writable stream"))?;
    if get_prop(&obj, "_closed", ctx)?.to_boolean() {
        return Err(throw_named(
            ctx,
            "InvalidStateError",
            "The stream is closed.",
        ));
    }
    Ok(obj)
}

fn buffer_bytes(obj: &JsObject, ctx: &mut Context) -> Vec<u8> {
    get_prop(obj, "_buffer", ctx)
        .ok()
        .and_then(|v| typed_array_bytes(&v, ctx))
        .unwrap_or_default()
}

fn make_uint8_array(bytes: &[u8], ctx: &mut Context) -> NativeResult {
    let ctor = ctx
        .global_object()
        .get(js_string!("Uint8Array"), ctx)?
        .as_object()
        .and_then(JsFunction::from_object)
        .ok_or_else(|| type_error("Uint8Array not available"))?;
    let buffer = crate::blob_bindings::make_array_buffer(bytes, ctx)?;
    let array = ctor.construct(&[buffer], None, ctx)?;
    Ok(BoaValue::from(array))
}

fn write_bytes(
    obj: &JsObject,
    data: &BoaValue,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> NativeResult {
    // Object form {type: 'seek'|'truncate'|'write', ...}.
    if let Some(data_obj) = data.as_object() {
        let is_blob = blob_of(data).is_some();
        let is_buffer = crate::blob_bindings::array_buffer_bytes(data).is_some();
        let is_view = typed_array_bytes(data, ctx).is_some();
        if !is_blob && !is_buffer && !is_view {
            let kind = get_prop(&data_obj, "type", ctx)?;
            if !kind.is_undefined() {
                let kind = kind.to_string(ctx)?.to_std_string_lossy();
                match kind.as_str() {
                    "seek" => {
                        let position = get_prop(&data_obj, "position", ctx)?;
                        return seek_stream(obj, &position, ctx);
                    }
                    "truncate" => {
                        let size = get_prop(&data_obj, "size", ctx)?;
                        return truncate_stream(obj, &size, ctx);
                    }
                    "write" => {
                        let position = get_prop(&data_obj, "position", ctx)?;
                        if !position.is_undefined() {
                            seek_stream(obj, &position, ctx)?;
                        }
                        let inner = get_prop(&data_obj, "data", ctx)?;
                        return write_bytes(obj, &inner, ctx, state);
                    }
                    _ => return Err(type_error("Unknown write type.")),
                }
            }
        }
    }
    let bytes = if let Some(s) = data.as_string() {
        s.to_std_string_lossy().into_bytes()
    } else if let Some(blob) = blob_of(data) {
        blob.bytes.as_ref().clone()
    } else if let Some(bytes) = crate::blob_bindings::array_buffer_bytes(data) {
        bytes
    } else if let Some(bytes) = typed_array_bytes(data, ctx) {
        bytes
    } else {
        return Err(type_error("Unsupported write data."));
    };
    let position = get_prop(obj, "_position", ctx)?.as_number().unwrap_or(0.0) as usize;
    let mut buffer = buffer_bytes(obj, ctx);
    let end = position + bytes.len();
    if end > buffer.len() {
        buffer.resize(end, 0);
        buffer[position..end].copy_from_slice(&bytes);
        let array = make_uint8_array(&buffer, ctx)?;
        set_prop(obj, "_buffer", array, ctx);
    } else {
        // Mutate in place (identity preserved, JS shape):
        // `this._buffer.set(bytes, this._position)`.
        let current = get_prop(obj, "_buffer", ctx)?;
        if let Some(current_obj) = current.as_object() {
            if let Ok(set) = get_prop(&current_obj, "set", ctx) {
                if let Some(set) = set.as_object().and_then(JsFunction::from_object) {
                    let chunk = make_uint8_array(&bytes, ctx)?;
                    let _ = set.call(
                        &current,
                        &[chunk, BoaValue::from(position as i32)],
                        ctx,
                    );
                }
            }
        }
    }
    set_prop(obj, "_position", BoaValue::from(end as i32), ctx);
    Ok(BoaValue::undefined())
}

fn seek_stream(obj: &JsObject, position: &BoaValue, ctx: &mut Context) -> NativeResult {
    let position = position.to_number(ctx)?;
    if !position.is_finite() || position < 0.0 {
        return Err(throw_named(
            ctx,
            "InvalidStateError",
            "Invalid seek position.",
        ));
    }
    set_prop(
        obj,
        "_position",
        BoaValue::from(position.floor() as i32),
        ctx,
    );
    Ok(BoaValue::undefined())
}

fn truncate_stream(obj: &JsObject, size: &BoaValue, ctx: &mut Context) -> NativeResult {
    let size = size.to_number(ctx)?.floor();
    if !size.is_finite() || size < 0.0 {
        return Err(throw_named(
            ctx,
            "InvalidStateError",
            "Invalid truncate size.",
        ));
    }
    let mut buffer = buffer_bytes(obj, ctx);
    buffer.resize(size as usize, 0);
    let array = make_uint8_array(&buffer, ctx)?;
    set_prop(obj, "_buffer", array, ctx);
    let position = get_prop(obj, "_position", ctx)?.as_number().unwrap_or(0.0);
    if position > size {
        set_prop(obj, "_position", BoaValue::from(size as i32), ctx);
    }
    Ok(BoaValue::undefined())
}

fn close_stream(
    obj: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> NativeResult {
    set_prop(obj, "_closed", BoaValue::from(true), ctx);
    let handle = get_prop(obj, "_handle", ctx)?;
    let buffer = buffer_bytes(obj, ctx);
    if let Some(path) = path_get(&handle, ctx, state) {
        std::fs::write(&path, &buffer).map_err(|e| {
            throw_named(ctx, "NotAllowedError", &format!("{path}: {e}"))
        })?;
    }
    if let Some(handle_obj) = handle.as_object() {
        let name = get_prop(&handle_obj, "_name", ctx)
            .ok()
            .and_then(|v| v.as_string().map(|s| s.to_std_string_lossy()))
            .unwrap_or_default();
        let last_modified = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as f64)
            .unwrap_or(0.0);
        let file = SelectedFile {
            name,
            type_: String::new(),
            last_modified,
            bytes: std::sync::Arc::new(buffer),
            path: None,
        };
        let file_obj = make_file_object(&file, ctx, state)?;
        set_prop(&handle_obj, "_file", BoaValue::from(file_obj), ctx);
    }
    Ok(BoaValue::undefined())
}

fn accepts_of(options: &BoaValue, ctx: &mut Context) -> Vec<String> {
    let mut accepts = Vec::new();
    let Some(options) = options.as_object() else {
        return accepts;
    };
    let Ok(types) = get_prop(&options, "types", ctx) else {
        return accepts;
    };
    let Some(types) = types.as_object() else {
        return accepts;
    };
    let len = get_prop(&types, "length", ctx)
        .ok()
        .and_then(|v| v.as_number())
        .unwrap_or(0.0) as usize;
    for i in 0..len {
        let Ok(t) = types.get(i as u32, ctx) else {
            continue;
        };
        let Some(t) = t.as_object() else { continue };
        let Ok(accept) = get_prop(&t, "accept", ctx) else {
            continue;
        };
        let Some(accept) = accept.as_object() else {
            continue;
        };
        if let Ok(keys) = accept.own_property_keys(ctx) {
            for key in keys {
                let boa_engine::property::PropertyKey::String(mime) = key else {
                    continue;
                };
                accepts.push(mime.to_std_string_lossy());
                if let Ok(exts) = accept.get(mime, ctx) {
                    if let Some(exts) = exts.as_object() {
                        let elen = get_prop(&exts, "length", ctx)
                            .ok()
                            .and_then(|v| v.as_number())
                            .unwrap_or(0.0) as usize;
                        for j in 0..elen {
                            if let Ok(ext) = exts.get(j as u32, ctx) {
                                if let Some(ext) = ext.as_string() {
                                    accepts.push(ext.to_std_string_lossy());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    accepts
}

#[derive(Clone, Copy, PartialEq)]
enum PickKind {
    Open,
    Save,
    Directory,
}

/// The `pick(setup)` core: detached file input + click,
/// deferred promise settled by change/cancel.
fn pick(
    kind: PickKind,
    options: &BoaValue,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> NativeResult {
    let document = ctx
        .global_object()
        .get(js_string!("document"), ctx)?
        .as_object()
        .ok_or_else(|| type_error("document not available"))?;
    let create = get_prop(&document, "createElement", ctx)?
        .as_object()
        .and_then(JsFunction::from_object)
        .ok_or_else(|| type_error("createElement not available"))?;
    let input = create
        .call(
            &BoaValue::from(document.clone()),
            &[js_str("input")],
            ctx,
        )?
        .as_object()
        .ok_or_else(|| type_error("createElement did not return an element"))?;
    set_prop(&input, "type", js_str("file"), ctx);
    let options_obj = options.as_object();
    match kind {
        PickKind::Open => {
            if let Some(options) = &options_obj {
                if get_prop(options, "multiple", ctx)
                    .map(|v| v.to_boolean())
                    .unwrap_or(false)
                {
                    set_prop(&input, "multiple", BoaValue::from(true), ctx);
                }
            }
            let accepts = accepts_of(options, ctx);
            if !accepts.is_empty() {
                set_prop(&input, "accept", js_str(&accepts.join(",")), ctx);
            }
        }
        PickKind::Save => {
            let accepts = accepts_of(options, ctx);
            if !accepts.is_empty() {
                set_prop(&input, "accept", js_str(&accepts.join(",")), ctx);
            }
            if let Some(options) = &options_obj {
                if let Ok(suggested) = get_prop(options, "suggestedName", ctx) {
                    if suggested.to_boolean() {
                        if let Ok(set_attr) = get_prop(&input, "setAttribute", ctx) {
                            if let Some(set_attr) =
                                set_attr.as_object().and_then(JsFunction::from_object)
                            {
                                let name = suggested.to_string(ctx)?.to_std_string_lossy();
                                let _ = set_attr.call(
                                    &BoaValue::from(input.clone()),
                                    &[js_str("data-suggested-name"), js_str(&name)],
                                    ctx,
                                );
                            }
                        }
                    }
                }
            }
        }
        PickKind::Directory => {
            set_prop(&input, "webkitdirectory", BoaValue::from(true), ctx);
        }
    }

    let (promise, id) = deferred_promise(ctx, state)?;
    // Keep the input alive until settlement.
    store_in_refs(
        state,
        &format!("__fs_pick_input_{id}"),
        BoaValue::from(input.clone()),
        ctx,
    );
    let settled = Rc::new(Cell::new(false));
    let add_listener = get_prop(&input, "addEventListener", ctx)?
        .as_object()
        .and_then(JsFunction::from_object)
        .ok_or_else(|| type_error("addEventListener not available"))?;

    let settled_change = settled.clone();
    let on_change = native_fn(ctx, "", 0, state, move |_this, _args, state, ctx| {
        if settled_change.replace(true) {
            return Ok(BoaValue::undefined());
        }
        let input = get_from_refs(state, &format!("__fs_pick_input_{id}"), ctx)
            .and_then(|v| v.as_object());
        crate::bindings::delete_from_refs(state, &format!("__fs_pick_input_{id}"), ctx);
        let files = input
            .and_then(|input| get_prop(&input, "files", ctx).ok())
            .and_then(|files| file_list_of(&files))
            .unwrap_or_default();
        if files.is_empty() {
            let reason = named_error(ctx, "AbortError", "The user aborted a request.")?;
            reject_deferred(ctx, state, id, reason);
            return Ok(BoaValue::undefined());
        }
        let result = (|| -> NativeResult {
            match kind {
                PickKind::Open => {
                    let mut handles = Vec::new();
                    for file in &files {
                        let file_obj = make_file_object(file, ctx, state)?;
                        handles.push(make_file_handle(
                            Some(BoaValue::from(file_obj)),
                            file.path.as_deref(),
                            &file.name,
                            ctx,
                            state,
                        )?);
                    }
                    Ok(BoaValue::from(JsArray::from_iter(handles, ctx)))
                }
                PickKind::Save => {
                    let file = &files[0];
                    let file_obj = make_file_object(file, ctx, state)?;
                    make_file_handle(
                        Some(BoaValue::from(file_obj)),
                        file.path.as_deref(),
                        &file.name,
                        ctx,
                        state,
                    )
                }
                PickKind::Directory => {
                    let file_paths: Vec<String> =
                        files.iter().filter_map(|f| f.path.clone()).collect();
                    if file_paths.is_empty() {
                        return Err(throw_named(
                            ctx,
                            "NotFoundError",
                            "Chosen directory has no readable files.",
                        ));
                    }
                    let split: Vec<Vec<&str>> =
                        file_paths.iter().map(|p| p.split('/').collect()).collect();
                    let mut prefix: Vec<&str> = split[0][..split[0].len() - 1].to_vec();
                    for parts in &split[1..] {
                        let dir = &parts[..parts.len() - 1];
                        let mut i = 0;
                        while i < prefix.len() && i < dir.len() && prefix[i] == dir[i] {
                            i += 1;
                        }
                        prefix.truncate(i);
                    }
                    let root = if prefix.is_empty() {
                        "/".to_string()
                    } else {
                        prefix.join("/")
                    };
                    let name = prefix.last().copied().unwrap_or("/");
                    make_dir_handle(name, &root, ctx, state)
                }
            }
        })();
        match result {
            Ok(value) => resolve_deferred(ctx, state, id, value),
            Err(err) => {
                let reason = err.into_opaque(ctx)?;
                reject_deferred(ctx, state, id, reason);
            }
        }
        Ok(BoaValue::undefined())
    });
    let settled_cancel = settled.clone();
    let on_cancel = native_fn(ctx, "", 0, state, move |_this, _args, state, ctx| {
        if settled_cancel.replace(true) {
            return Ok(BoaValue::undefined());
        }
        crate::bindings::delete_from_refs(state, &format!("__fs_pick_input_{id}"), ctx);
        let reason = named_error(ctx, "AbortError", "The user aborted a request.")?;
        reject_deferred(ctx, state, id, reason);
        Ok(BoaValue::undefined())
    });
    add_listener.call(
        &BoaValue::from(input.clone()),
        &[js_str("change"), BoaValue::from(on_change)],
        ctx,
    )?;
    add_listener.call(
        &BoaValue::from(input.clone()),
        &[js_str("cancel"), BoaValue::from(on_cancel)],
        ctx,
    )?;
    let click = get_prop(&input, "click", ctx)?
        .as_object()
        .and_then(JsFunction::from_object)
        .ok_or_else(|| type_error("click not available"))?;
    click.call(&BoaValue::from(input), &[], ctx)?;
    Ok(promise)
}

pub(crate) fn install_file_picker(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // FileSystemHandle
    let (handle_ctor, handle_proto) =
        build_class(ctx, state, "FileSystemHandle", 2, None, "__fs_handle_proto", |this, args, _state, ctx| {
            let obj = this_obj(this).ok_or_else(|| type_error("not an object"))?;
            set_prop(
                &obj,
                "_kind",
                args.first().cloned().unwrap_or_else(BoaValue::undefined),
                ctx,
            );
            set_prop(
                &obj,
                "_name",
                args.get(1).cloned().unwrap_or_else(BoaValue::undefined),
                ctx,
            );
            Ok(this.clone())
        })?;
    getter(&handle_proto, ctx, state, "kind", |this, _args, _state, ctx| {
        match this_obj(this) {
            Some(obj) => get_prop(&obj, "_kind", ctx),
            None => Ok(BoaValue::undefined()),
        }
    })?;
    getter(&handle_proto, ctx, state, "name", |this, _args, _state, ctx| {
        match this_obj(this) {
            Some(obj) => get_prop(&obj, "_name", ctx),
            None => Ok(BoaValue::undefined()),
        }
    })?;
    method(
        &handle_proto,
        ctx,
        state,
        "isSameEntry",
        1,
        |this, args, state, ctx| {
            let result = (|| -> NativeResult {
                let other = args.first().cloned().unwrap_or_else(BoaValue::undefined);
                if this == &other {
                    return Ok(BoaValue::from(true));
                }
                let a = path_get(this, ctx, state);
                let b = path_get(&other, ctx, state);
                Ok(BoaValue::from(match (a, b) {
                    (Some(a), Some(b)) => a == b,
                    _ => false,
                }))
            })();
            async_result(ctx, result)
        },
    );
    for name in ["queryPermission", "requestPermission"] {
        method(&handle_proto, ctx, state, name, 0, |_this, _args, _state, ctx| {
            async_result(ctx, Ok(js_str("granted")))
        });
    }

    // FileSystemWritableFileStream
    let (writable_ctor, writable_proto) = build_class(
        ctx,
        state,
        "FileSystemWritableFileStream",
        2,
        None,
        "__fs_writable_proto",
        |this, args, _state, ctx| {
            let obj = this_obj(this).ok_or_else(|| type_error("not an object"))?;
            set_prop(
                &obj,
                "_handle",
                args.first().cloned().unwrap_or_else(BoaValue::undefined),
                ctx,
            );
            set_prop(
                &obj,
                "_buffer",
                args.get(1).cloned().unwrap_or_else(BoaValue::undefined),
                ctx,
            );
            set_prop(&obj, "_position", BoaValue::from(0), ctx);
            set_prop(&obj, "_closed", BoaValue::from(false), ctx);
            set_prop(&obj, "_locked", BoaValue::from(false), ctx);
            Ok(this.clone())
        },
    )?;
    store_in_refs(
        state,
        "__fs_writable_proto",
        BoaValue::from(writable_proto.clone()),
        ctx,
    );
    getter(&writable_proto, ctx, state, "locked", |this, _args, _state, ctx| {
        match this_obj(this) {
            Some(obj) => get_prop(&obj, "_locked", ctx),
            None => Ok(BoaValue::undefined()),
        }
    })?;
    method(
        &writable_proto,
        ctx,
        state,
        "_assertOpen",
        0,
        |this, _args, _state, ctx| {
            assert_open(this, ctx)?;
            Ok(BoaValue::undefined())
        },
    );
    method(
        &writable_proto,
        ctx,
        state,
        "_bytes",
        1,
        |_this, args, _state, ctx| {
            let result = (|| -> NativeResult {
                let data = args.first().cloned().unwrap_or_else(BoaValue::undefined);
                let bytes = if let Some(s) = data.as_string() {
                    s.to_std_string_lossy().into_bytes()
                } else if let Some(blob) = blob_of(&data) {
                    blob.bytes.as_ref().clone()
                } else if let Some(bytes) = crate::blob_bindings::array_buffer_bytes(&data) {
                    bytes
                } else if let Some(bytes) = typed_array_bytes(&data, ctx) {
                    bytes
                } else {
                    return Err(type_error("Unsupported write data."));
                };
                make_uint8_array(&bytes, ctx)
            })();
            async_result(ctx, result)
        },
    );
    method(
        &writable_proto,
        ctx,
        state,
        "write",
        1,
        |this, args, state, ctx| {
            let result = (|| -> NativeResult {
                let obj = assert_open(this, ctx)?;
                let data = args.first().cloned().unwrap_or_else(BoaValue::undefined);
                write_bytes(&obj, &data, ctx, state)
            })();
            async_result(ctx, result)
        },
    );
    method(
        &writable_proto,
        ctx,
        state,
        "seek",
        1,
        |this, args, _state, ctx| {
            let result = (|| -> NativeResult {
                let obj = assert_open(this, ctx)?;
                let position = args.first().cloned().unwrap_or_else(BoaValue::undefined);
                seek_stream(&obj, &position, ctx)
            })();
            async_result(ctx, result)
        },
    );
    method(
        &writable_proto,
        ctx,
        state,
        "truncate",
        1,
        |this, args, _state, ctx| {
            let result = (|| -> NativeResult {
                let obj = assert_open(this, ctx)?;
                let size = args.first().cloned().unwrap_or_else(BoaValue::undefined);
                truncate_stream(&obj, &size, ctx)
            })();
            async_result(ctx, result)
        },
    );
    method(
        &writable_proto,
        ctx,
        state,
        "close",
        0,
        |this, _args, state, ctx| {
            let result = (|| -> NativeResult {
                let obj = assert_open(this, ctx)?;
                close_stream(&obj, ctx, state)
            })();
            async_result(ctx, result)
        },
    );
    method(
        &writable_proto,
        ctx,
        state,
        "abort",
        0,
        |this, _args, _state, ctx| {
            let result = (|| -> NativeResult {
                if let Some(obj) = this_obj(this) {
                    set_prop(&obj, "_closed", BoaValue::from(true), ctx);
                    let empty = make_uint8_array(&[], ctx)?;
                    set_prop(&obj, "_buffer", empty, ctx);
                }
                Ok(BoaValue::undefined())
            })();
            async_result(ctx, result)
        },
    );
    method(
        &writable_proto,
        ctx,
        state,
        "getWriter",
        0,
        |this, _args, state, ctx| {
            let obj = this_obj(this).ok_or_else(|| type_error("not a writable stream"))?;
            if get_prop(&obj, "_locked", ctx)?.to_boolean() {
                return Err(type_error("Stream is locked."));
            }
            set_prop(&obj, "_locked", BoaValue::from(true), ctx);
            let id = crate::bindings::next_ref_id(state);
            store_in_refs(state, &format!("__fs_writer_stream_{id}"), this.clone(), ctx);
            let writer = ObjectInitializer::new(ctx).build();
            set_prop(
                &writer,
                "ready",
                promise_resolve(ctx, BoaValue::undefined())?,
                ctx,
            );
            set_prop(
                &writer,
                "closed",
                promise_resolve(ctx, BoaValue::undefined())?,
                ctx,
            );
            set_prop(&writer, "desiredSize", BoaValue::from(1), ctx);
            let write = native_fn(ctx, "write", 1, state, move |_this, args, state, ctx| {
                let stream = get_from_refs(state, &format!("__fs_writer_stream_{id}"), ctx)
                    .unwrap_or_else(BoaValue::undefined);
                let result = (|| -> NativeResult {
                    let obj = assert_open(&stream, ctx)?;
                    let data = args.first().cloned().unwrap_or_else(BoaValue::undefined);
                    write_bytes(&obj, &data, ctx, state)
                })();
                async_result(ctx, result)
            });
            define_method(&writer, "write", write, ctx);
            let close = native_fn(ctx, "close", 0, state, move |_this, _args, state, ctx| {
                let stream = get_from_refs(state, &format!("__fs_writer_stream_{id}"), ctx)
                    .unwrap_or_else(BoaValue::undefined);
                let result = (|| -> NativeResult {
                    let obj = assert_open(&stream, ctx)?;
                    close_stream(&obj, ctx, state)?;
                    set_prop(&obj, "_locked", BoaValue::from(false), ctx);
                    Ok(BoaValue::undefined())
                })();
                async_result(ctx, result)
            });
            define_method(&writer, "close", close, ctx);
            let abort = native_fn(ctx, "abort", 0, state, move |_this, _args, state, ctx| {
                let stream = get_from_refs(state, &format!("__fs_writer_stream_{id}"), ctx)
                    .unwrap_or_else(BoaValue::undefined);
                let result = (|| -> NativeResult {
                    if let Some(obj) = this_obj(&stream) {
                        set_prop(&obj, "_closed", BoaValue::from(true), ctx);
                        let empty = make_uint8_array(&[], ctx)?;
                        set_prop(&obj, "_buffer", empty, ctx);
                        set_prop(&obj, "_locked", BoaValue::from(false), ctx);
                    }
                    Ok(BoaValue::undefined())
                })();
                async_result(ctx, result)
            });
            define_method(&writer, "abort", abort, ctx);
            let release = native_fn(
                ctx,
                "releaseLock",
                0,
                state,
                move |_this, _args, state, ctx| {
                    if let Some(stream) =
                        get_from_refs(state, &format!("__fs_writer_stream_{id}"), ctx)
                    {
                        if let Some(obj) = this_obj(&stream) {
                            set_prop(&obj, "_locked", BoaValue::from(false), ctx);
                        }
                    }
                    Ok(BoaValue::undefined())
                },
            );
            define_method(&writer, "releaseLock", release, ctx);
            Ok(BoaValue::from(writer))
        },
    );

    // FileSystemFileHandle
    let parent = (handle_ctor.clone(), handle_proto.clone());
    let (file_ctor, file_proto) = build_class(
        ctx,
        state,
        "FileSystemFileHandle",
        2,
        Some(&parent),
        "__fs_file_handle_proto",
        |this, args, state, ctx| {
            let obj = this_obj(this).ok_or_else(|| type_error("not an object"))?;
            let file = args.first().cloned().unwrap_or_else(BoaValue::undefined);
            let path = args
                .get(1)
                .and_then(|v| v.as_string().map(|s| s.to_std_string_lossy()));
            let name = if file.to_boolean() {
                file.as_object()
                    .and_then(|o| get_prop(&o, "name", ctx).ok())
                    .and_then(|v| v.as_string().map(|s| s.to_std_string_lossy()))
                    .unwrap_or_default()
            } else {
                path.as_deref()
                    .unwrap_or_default()
                    .split('/')
                    .last()
                    .unwrap_or_default()
                    .to_string()
            };
            set_prop(&obj, "_kind", js_str("file"), ctx);
            set_prop(&obj, "_name", js_str(&name), ctx);
            set_prop(
                &obj,
                "_file",
                if file.to_boolean() {
                    file
                } else {
                    BoaValue::null()
                },
                ctx,
            );
            if let Some(path) = &path {
                if !path.is_empty() {
                    path_set(&obj, path, ctx, state);
                }
            }
            Ok(this.clone())
        },
    )?;
    store_in_refs(
        state,
        "__fs_file_handle_proto",
        BoaValue::from(file_proto.clone()),
        ctx,
    );
    method(
        &file_proto,
        ctx,
        state,
        "getFile",
        0,
        |this, _args, state, ctx| {
            let result = (|| -> NativeResult {
                if let Some(path) = path_get(this, ctx, state) {
                    let bytes = std::fs::read(&path).map_err(|e| {
                        throw_named(ctx, "NotFoundError", &format!("{path}: {e}"))
                    })?;
                    let name = std::path::Path::new(&path)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.clone());
                    let last_modified = std::fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as f64)
                        .unwrap_or(0.0);
                    let file = SelectedFile {
                        name: name.clone(),
                        type_: mime_guess(&name).to_string(),
                        last_modified,
                        bytes: std::sync::Arc::new(bytes),
                        path: None,
                    };
                    let file_obj = make_file_object(&file, ctx, state)?;
                    if let Some(obj) = this_obj(this) {
                        set_prop(&obj, "_file", BoaValue::from(file_obj.clone()), ctx);
                    }
                    return Ok(BoaValue::from(file_obj));
                }
                if let Some(obj) = this_obj(this) {
                    let file = get_prop(&obj, "_file", ctx)?;
                    if file.to_boolean() {
                        return Ok(file);
                    }
                }
                Err(throw_named(
                    ctx,
                    "NotFoundError",
                    "No file behind this handle.",
                ))
            })();
            async_result(ctx, result)
        },
    );
    method(
        &file_proto,
        ctx,
        state,
        "createWritable",
        1,
        |this, args, state, ctx| {
            let result = (|| -> NativeResult {
                let Some(path) = path_get(this, ctx, state) else {
                    return Err(throw_named(
                        ctx,
                        "NotSupportedError",
                        "createWritable needs a file chosen from disk.",
                    ));
                };
                let mut buffer: Vec<u8> = Vec::new();
                let keep = args
                    .first()
                    .and_then(|v| v.as_object())
                    .and_then(|o| get_prop(&o, "keepExistingData", ctx).ok())
                    .map(|v| v.to_boolean())
                    .unwrap_or(false);
                if keep {
                    buffer = std::fs::read(&path).map_err(|e| {
                        throw_named(ctx, "NotFoundError", &format!("{path}: {e}"))
                    })?;
                }
                let proto = proto_from_refs(state, "__fs_writable_proto", ctx)?;
                let obj = new_with_proto(proto, ctx);
                set_prop(&obj, "_handle", this.clone(), ctx);
                let array = make_uint8_array(&buffer, ctx)?;
                set_prop(&obj, "_buffer", array, ctx);
                set_prop(&obj, "_position", BoaValue::from(0), ctx);
                set_prop(&obj, "_closed", BoaValue::from(false), ctx);
                set_prop(&obj, "_locked", BoaValue::from(false), ctx);
                Ok(BoaValue::from(obj))
            })();
            async_result(ctx, result)
        },
    );

    // FileSystemDirectoryHandle
    let (dir_ctor, dir_proto) = build_class(
        ctx,
        state,
        "FileSystemDirectoryHandle",
        2,
        Some(&parent),
        "__fs_dir_handle_proto",
        |this, args, state, ctx| {
            let obj = this_obj(this).ok_or_else(|| type_error("not an object"))?;
            set_prop(&obj, "_kind", js_str("directory"), ctx);
            set_prop(
                &obj,
                "_name",
                args.first().cloned().unwrap_or_else(BoaValue::undefined),
                ctx,
            );
            if let Some(path) = args
                .get(1)
                .and_then(|v| v.as_string().map(|s| s.to_std_string_lossy()))
            {
                path_set(&obj, &path, ctx, state);
            }
            Ok(this.clone())
        },
    )?;
    store_in_refs(
        state,
        "__fs_dir_handle_proto",
        BoaValue::from(dir_proto.clone()),
        ctx,
    );
    method(
        &dir_proto,
        ctx,
        state,
        "_entries",
        0,
        |this, _args, state, ctx| {
            let entries = entries_of(this, ctx, state)?;
            let items: Vec<BoaValue> = entries
                .into_iter()
                .map(|(name, handle)| {
                    BoaValue::from(JsArray::from_iter([js_str(&name), handle], ctx))
                })
                .collect();
            Ok(BoaValue::from(JsArray::from_iter(items, ctx)))
        },
    );
    method(
        &dir_proto,
        ctx,
        state,
        "entries",
        0,
        |this, _args, state, ctx| {
            let entries = entries_of(this, ctx, state)?;
            let items: Vec<BoaValue> = entries
                .into_iter()
                .map(|(name, handle)| {
                    BoaValue::from(JsArray::from_iter([js_str(&name), handle], ctx))
                })
                .collect();
            async_iterable(items, ctx, state)
        },
    );
    method(&dir_proto, ctx, state, "keys", 0, |this, _args, state, ctx| {
        let entries = entries_of(this, ctx, state)?;
        let items: Vec<BoaValue> = entries.into_iter().map(|(name, _)| js_str(&name)).collect();
        async_iterable(items, ctx, state)
    });
    method(
        &dir_proto,
        ctx,
        state,
        "values",
        0,
        |this, _args, state, ctx| {
            let entries = entries_of(this, ctx, state)?;
            let items: Vec<BoaValue> = entries.into_iter().map(|(_, handle)| handle).collect();
            async_iterable(items, ctx, state)
        },
    );
    // Symbol.asyncIterator === entries (same function object).
    if let Ok(entries_fn) = get_prop(&dir_proto, "entries", ctx) {
        let desc = PropertyDescriptor::builder()
            .value(entries_fn)
            .writable(true)
            .enumerable(false)
            .configurable(true)
            .build();
        dir_proto.insert_property(boa_engine::JsSymbol::async_iterator(), desc);
    }
    method(
        &dir_proto,
        ctx,
        state,
        "getFileHandle",
        2,
        |this, args, state, ctx| {
            let result = (|| -> NativeResult {
                let name = check_name(
                    args.first().unwrap_or(&BoaValue::undefined()),
                    ctx,
                )?;
                let dir = path_get(this, ctx, state).unwrap_or_default();
                let child = join_path(&dir, &name);
                let kind = match std::fs::metadata(&child) {
                    Ok(m) if m.is_dir() => Some("directory"),
                    Ok(m) if m.is_file() => Some("file"),
                    _ => None,
                };
                match kind {
                    Some("file") => make_file_handle(None, Some(&child), &name, ctx, state),
                    Some(_) => Err(throw_named(
                        ctx,
                        "TypeMismatchError",
                        "A directory exists with that name.",
                    )),
                    None => {
                        let create = args
                            .get(1)
                            .and_then(|v| v.as_object())
                            .and_then(|o| get_prop(&o, "create", ctx).ok())
                            .map(|v| v.to_boolean())
                            .unwrap_or(false);
                        if create {
                            std::fs::OpenOptions::new()
                                .write(true)
                                .create_new(true)
                                .open(&child)
                                .map_err(|e| {
                                    throw_named(
                                        ctx,
                                        "InvalidModificationError",
                                        &format!("{child}: {e}"),
                                    )
                                })?;
                            make_file_handle(None, Some(&child), &name, ctx, state)
                        } else {
                            Err(throw_named(ctx, "NotFoundError", "File not found."))
                        }
                    }
                }
            })();
            async_result(ctx, result)
        },
    );
    method(
        &dir_proto,
        ctx,
        state,
        "getDirectoryHandle",
        2,
        |this, args, state, ctx| {
            let result = (|| -> NativeResult {
                let name = check_name(
                    args.first().unwrap_or(&BoaValue::undefined()),
                    ctx,
                )?;
                let dir = path_get(this, ctx, state).unwrap_or_default();
                let child = join_path(&dir, &name);
                let kind = match std::fs::metadata(&child) {
                    Ok(m) if m.is_dir() => Some("directory"),
                    Ok(m) if m.is_file() => Some("file"),
                    _ => None,
                };
                match kind {
                    Some("directory") => make_dir_handle(&name, &child, ctx, state),
                    Some(_) => Err(throw_named(
                        ctx,
                        "TypeMismatchError",
                        "A file exists with that name.",
                    )),
                    None => {
                        let create = args
                            .get(1)
                            .and_then(|v| v.as_object())
                            .and_then(|o| get_prop(&o, "create", ctx).ok())
                            .map(|v| v.to_boolean())
                            .unwrap_or(false);
                        if create {
                            std::fs::create_dir(&child).map_err(|e| {
                                throw_named(
                                    ctx,
                                    "InvalidModificationError",
                                    &format!("{child}: {e}"),
                                )
                            })?;
                            make_dir_handle(&name, &child, ctx, state)
                        } else {
                            Err(throw_named(
                                ctx,
                                "NotFoundError",
                                "Directory not found.",
                            ))
                        }
                    }
                }
            })();
            async_result(ctx, result)
        },
    );
    method(
        &dir_proto,
        ctx,
        state,
        "removeEntry",
        2,
        |this, args, state, ctx| {
            let result = (|| -> NativeResult {
                let name = check_name(
                    args.first().unwrap_or(&BoaValue::undefined()),
                    ctx,
                )?;
                let dir = path_get(this, ctx, state).unwrap_or_default();
                let child = join_path(&dir, &name);
                let recursive = args
                    .get(1)
                    .and_then(|v| v.as_object())
                    .and_then(|o| get_prop(&o, "recursive", ctx).ok())
                    .map(|v| v.to_boolean())
                    .unwrap_or(false);
                let meta = std::fs::metadata(&child).map_err(|e| {
                    throw_named(ctx, "NotFoundError", &format!("{child}: {e}"))
                })?;
                let result = if meta.is_dir() {
                    if recursive {
                        std::fs::remove_dir_all(&child)
                    } else {
                        std::fs::remove_dir(&child)
                    }
                } else {
                    std::fs::remove_file(&child)
                };
                result.map_err(|e| {
                    throw_named(
                        ctx,
                        "InvalidModificationError",
                        &format!("{child}: {e}"),
                    )
                })?;
                Ok(BoaValue::undefined())
            })();
            async_result(ctx, result)
        },
    );
    method(
        &dir_proto,
        ctx,
        state,
        "resolve",
        1,
        |this, args, state, ctx| {
            let result = (|| -> NativeResult {
                let dir = path_get(this, ctx, state);
                let other = args.first().cloned().unwrap_or_else(BoaValue::undefined);
                let target = path_get(&other, ctx, state);
                let (Some(dir), Some(target)) = (dir, target) else {
                    return Ok(BoaValue::null());
                };
                if target == dir {
                    return Ok(BoaValue::from(JsArray::from_iter(
                        Vec::<BoaValue>::new(),
                        ctx,
                    )));
                }
                let prefix = format!("{dir}/");
                if !target.starts_with(&prefix) {
                    return Ok(BoaValue::null());
                }
                let parts: Vec<BoaValue> = target[prefix.len()..]
                    .split('/')
                    .map(js_str)
                    .collect();
                Ok(BoaValue::from(JsArray::from_iter(parts, ctx)))
            })();
            async_result(ctx, result)
        },
    );

    define_global(ctx, "FileSystemHandle", BoaValue::from(handle_ctor))?;
    define_global(ctx, "FileSystemFileHandle", BoaValue::from(file_ctor))?;
    define_global(
        ctx,
        "FileSystemDirectoryHandle",
        BoaValue::from(dir_ctor),
    )?;
    define_global(
        ctx,
        "FileSystemWritableFileStream",
        BoaValue::from(writable_ctor),
    )?;

    for (name, kind) in [
        ("showOpenFilePicker", PickKind::Open),
        ("showSaveFilePicker", PickKind::Save),
        ("showDirectoryPicker", PickKind::Directory),
    ] {
        let func = native_fn(ctx, name, 1, state, move |_this, args, state, ctx| {
            let options = args.first().cloned().unwrap_or_else(BoaValue::undefined);
            // JS: options = options || {}
            let options = if options.to_boolean() {
                options
            } else {
                BoaValue::from(ObjectInitializer::new(ctx).build())
            };
            pick(kind, &options, ctx, state)
        });
        define_global(ctx, name, BoaValue::from(func))?;
    }
    Ok(())
}
