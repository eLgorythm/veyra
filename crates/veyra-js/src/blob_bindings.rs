//! `Blob` (M83) — constructor from parts, `size` / `type`,
//! `slice`, and the async `text()` / `arrayBuffer()`.
//! `File` + `FileList` (M195) live here too: a `File` is a
//! `BlobData` with `file` metadata on the `File` prototype
//! (which chains to the `Blob` prototype, so `instanceof
//! Blob` and the Blob methods work unchanged); a `FileList`
//! is a snapshot object over `Vec<SelectedFile>`.
//!
//! Design (plan §2.2): bytes live in a shared `Rc<Vec<u8>>`
//! so `FileReader` / `fetch` / XHR read the same bytes without
//! copying (only `slice` copies its sub-range). `text()` /
//! `arrayBuffer()` return real promises via a deferred promise
//! (`deferred_promise` in `bindings.rs`): the bytes are already
//! in memory, but the promise resolves through ONE `GenericJob`
//! on `drain_jobs` — never synchronously inside the native call
//! (the M81 shape).
//!
//! `type` is lowercased and sanitized (non-ASCII / controls
//! stripped); anything else in `options` is ignored
//! (documented). `stream()` (M253) wraps the shared bytes in
//! a ReadableStream (64 KiB chunks).

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue,
};
use boa_engine::object::{
    builtins::{JsArrayBuffer, JsDataView, JsFunction, JsTypedArray},
    FunctionObjectBuilder, ObjectInitializer,
};
use boa_engine::object::builtins::AlignedVec;
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use boa_engine::symbol::JsSymbol;

use crate::bindings::{
    define_accessor, define_data, get_from_refs, js_str, native_fn, resolve_deferred,
    deferred_promise, set_method, store_in_refs, type_error,
};
use crate::runtime::{boa_error_to_js, HostState, JsError, SelectedFile};

/// The shared bytes of one `Blob` (plus its MIME type).
/// `bytes` is an `Rc` so `FileReader` / `fetch` / XHR share it
/// without copying; the empty `Trace` impl is sound (plain Rust
/// data only).
#[derive(Debug, Clone)]
pub(crate) struct BlobData {
    pub bytes: Rc<Vec<u8>>,
    pub type_: String,
    /// M195: `Some((name, last_modified))` when this blob is
    /// a `File`; `None` for a plain `Blob`. The prototype
    /// decides `instanceof File`; this decides the `name` /
    /// `lastModified` getters and the FormData filename.
    pub file: Option<(String, f64)>,
    /// M229: on-disk path behind a selected `File` (see
    /// `SelectedFile::path`); internal only.
    pub path: Option<String>,
}

unsafe impl Trace for BlobData {
    custom_trace!(this, _mark, {});
}

impl Finalize for BlobData {}

impl JsData for BlobData {}

/// Sanitize a Blob `type` per spec (lowercased; non-ASCII /
/// controls stripped). Full MIME-type validation is Tier 2 —
/// an invalid-but-printable string passes through.
pub(crate) fn sanitize_blob_type(raw: &str) -> String {
    raw.to_ascii_lowercase()
        .chars()
        .filter(|c| (0x20..=0x7e).contains(&(*c as u32)))
        .collect()
}

/// `this` must be a `Blob` wrapper.
fn this_blob(this: &BoaValue) -> Result<BlobData, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-Blob object"));
    };
    let Some(data) = obj.downcast_ref::<BlobData>() else {
        return Err(type_error("method called on a non-Blob object"));
    };
    Ok((*data).clone())
}

/// The `Blob` behind a JS value, if it is one (shared bytes —
/// no copy). Used by `FormData` / `fetch` / XHR body wiring.
pub(crate) fn blob_of(value: &BoaValue) -> Option<BlobData> {
    let obj = value.as_object()?;
    obj.downcast_ref::<BlobData>().map(|d| (*d).clone())
}

/// Build a fresh `Blob` JS object around shared bytes.
pub(crate) fn make_blob_object(
    bytes: Rc<Vec<u8>>,
    type_: String,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__blob_proto", ctx).and_then(|v| v.as_object()) {
        Some(proto) => proto,
        None => return Err(type_error("Blob prototype not installed")),
    };
    Ok(ObjectInitializer::with_native_data_and_proto(
        BlobData {
            bytes,
            type_,
            file: None,
            path: None,
        },
        proto,
        ctx,
    )
    .build())
}

/// Build a fresh `File` JS object (M195) around shared bytes.
/// The `File` prototype chains to the `Blob` prototype, so
/// `size` / `type` / `slice` / `text` / `arrayBuffer` are
/// inherited; `slice()` on a File returns a plain `Blob`
/// (spec — `make_blob_object` above).
pub(crate) fn make_file_object(
    file: &SelectedFile,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__file_proto", ctx).and_then(|v| v.as_object()) {
        Some(proto) => proto,
        None => return Err(type_error("File prototype not installed")),
    };
    Ok(ObjectInitializer::with_native_data_and_proto(
        BlobData {
            bytes: Rc::new(file.bytes.as_ref().clone()),
            type_: file.type_.clone(),
            file: Some((file.name.clone(), file.last_modified)),
            path: file.path.clone(),
        },
        proto,
        ctx,
    )
    .build())
}

/// The `SelectedFile` behind a JS `File` value, if it is one
/// (a plain `Blob` is not). Used by the `input.files` setter.
pub(crate) fn selected_file_of(value: &BoaValue) -> Option<SelectedFile> {
    let blob = blob_of(value)?;
    let (name, last_modified) = blob.file?;
    Some(SelectedFile {
        name,
        type_: blob.type_,
        last_modified,
        bytes: std::sync::Arc::new(blob.bytes.as_ref().clone()),
        path: blob.path,
    })
}

/// Build a fresh `ArrayBuffer` JS value holding a copy of
/// `bytes` (M83 §0.1: Boa 0.22 exposes `ArrayBuffer` —
/// `typeof ArrayBuffer === "function"` in a Veyra page).
pub(crate) fn make_array_buffer(bytes: &[u8], ctx: &mut Context) -> Result<BoaValue, BoaError> {
    let block = AlignedVec::from_iter(0, bytes.iter().copied());
    let buffer = JsArrayBuffer::from_byte_block(block, ctx)?;
    Ok(BoaValue::from(buffer))
}

/// The bytes behind an `ArrayBuffer` value, if it is one.
pub(crate) fn array_buffer_bytes(value: &BoaValue) -> Option<Vec<u8>> {
    let obj = value.as_object()?;
    let buffer = JsArrayBuffer::from_object(obj.clone()).ok()?;
    buffer.data().map(|d| d.to_vec())
}

/// The bytes behind an `ArrayBufferView` (typed array or
/// `DataView`) value, if it is one — the view's byte range
/// only, not the whole underlying buffer (the IndexedDB
/// `boa_to_idb_value` shape).
pub(crate) fn typed_array_bytes(value: &BoaValue, ctx: &mut Context) -> Option<Vec<u8>> {
    let obj = value.as_object()?;
    if let Ok(typed) = JsTypedArray::from_object(obj.clone()) {
        let offset = typed.byte_offset(ctx).unwrap_or(0);
        let len = typed.byte_length(ctx).unwrap_or(0);
        return view_bytes(&typed.buffer(ctx).ok()?, offset, len);
    }
    if let Ok(view) = JsDataView::from_object(obj.clone()) {
        let offset = view.byte_offset(ctx).ok()? as usize;
        let len = view.byte_length(ctx).ok()? as usize;
        return view_bytes(&view.buffer(ctx).ok()?, offset, len);
    }
    None
}

/// Slice `[offset, offset+len)` out of an `ArrayBuffer` value.
fn view_bytes(buffer_value: &BoaValue, offset: usize, len: usize) -> Option<Vec<u8>> {
    let buffer_obj = buffer_value.as_object()?;
    let buffer = JsArrayBuffer::from_object(buffer_obj.clone()).ok()?;
    let data = buffer.data()?;
    let end = offset.saturating_add(len).min(data.len());
    let start = offset.min(data.len());
    Some(data[start..end].to_vec())
}

/// Flatten one Blob part to bytes: strings → UTF-8, `Blob`s →
///
/// their bytes, `ArrayBuffer`s / views → their bytes, anything
/// else → its string form (spec).
fn part_bytes(part: &BoaValue, ctx: &mut Context) -> Result<Vec<u8>, BoaError> {
    if part.is_string() {
        return Ok(part.to_string(ctx)?.to_std_string_lossy().into_bytes());
    }
    if let Some(blob) = blob_of(part) {
        return Ok(blob.bytes.as_ref().clone());
    }
    if let Some(bytes) = array_buffer_bytes(part) {
        return Ok(bytes);
    }
    if let Some(bytes) = typed_array_bytes(part, ctx) {
        return Ok(bytes);
    }
    Ok(part.to_string(ctx)?.to_std_string_lossy().into_bytes())
}

/// Enqueue a job that resolves one deferred promise with a
/// value computed at drain time. The job never returns `Err`.
fn schedule_resolve<F>(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    id: u64,
    compute: F,
) where
    F: FnOnce(&mut Context) -> BoaValue + 'static,
{
    let state2 = state.clone();
    let realm = ctx.realm().clone();
    ctx.enqueue_job(
        boa_engine::job::GenericJob::new(
            move |ctx: &mut Context| {
                let value = compute(ctx);
                resolve_deferred(ctx, &state2, id, value);
                state2.borrow_mut().host_jobs_run += 1;
                Ok(BoaValue::undefined())
            },
            realm,
        )
        .into(),
    );
}

fn build_blob_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    set_method(&proto, ctx, state, "slice", 0, |this, args, _state, ctx| {
        let blob = this_blob(this)?;
        let size = blob.bytes.len() as i64;
        // WebIDL `long long`, clamped to [0, size]; negative
        // values count back from the end (spec).
        let parse_bound = |v: Option<&BoaValue>, default: i64| -> i64 {
            let n = v
                .and_then(|x| x.as_number())
                .unwrap_or(default as f64) as i64;
            if n < 0 {
                (size + n).max(0)
            } else {
                n.min(size)
            }
        };
        let start = parse_bound(args.first(), 0);
        let end = parse_bound(args.get(1), size);
        let (start, end) = if end < start {
            (start, start)
        } else {
            (start, end)
        };
        let type_ = match args.get(2) {
            Some(v) if !v.is_undefined() && !v.is_null() => {
                sanitize_blob_type(&v.to_string(ctx)?.to_std_string_lossy())
            }
            _ => blob.type_.clone(),
        };
        let bytes: Rc<Vec<u8>> =
            Rc::new(blob.bytes[start as usize..end as usize].to_vec());
        Ok(BoaValue::from(make_blob_object(
            bytes,
            type_,
            ctx,
            _state,
        )?))
    });

    set_method(&proto, ctx, state, "stream", 0, |this, _args, state, ctx| {
        let blob = this_blob(this)?;
        crate::streams_bindings::make_bytes_stream(&blob.bytes, ctx, state)
    });

    set_method(&proto, ctx, state, "text", 0, |this, _args, state, ctx| {
        let blob = this_blob(this)?;
        let (promise, id) = deferred_promise(ctx, state)?;
        let bytes = blob.bytes.clone();
        schedule_resolve(ctx, state, id, move |_ctx| {
            js_str(&String::from_utf8_lossy(&bytes))
        });
        Ok(promise)
    });

    set_method(
        &proto,
        ctx,
        state,
        "arrayBuffer",
        0,
        |this, _args, state, ctx| {
            let blob = this_blob(this)?;
            let (promise, id) = deferred_promise(ctx, state)?;
            let bytes = blob.bytes.clone();
            schedule_resolve(ctx, state, id, move |ctx| {
                // Bytes are in memory; construction cannot fail
                // in practice — fall back to `undefined` on the
                // (unreachable) error path rather than leaving
                // the promise pending forever.
                make_array_buffer(&bytes, ctx).unwrap_or(BoaValue::undefined())
            });
            Ok(promise)
        },
    );

    let get = native_fn(ctx, "get size", 0, state, |this, _args, _state, _ctx| {
        let blob = this_blob(this)?;
        Ok(BoaValue::from(blob.bytes.len() as f64))
    });
    define_accessor(&proto, "size", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get type", 0, state, |this, _args, _state, _ctx| {
        let blob = this_blob(this)?;
        Ok(js_str(&blob.type_))
    });
    define_accessor(&proto, "type", Some(get), None, ctx)?;

    Ok(proto)
}

fn build_blob_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let proto = build_blob_proto(ctx, state)?;
    crate::bindings::store_in_refs(state, "__blob_proto", BoaValue::from(proto.clone()), ctx);

    let native = crate::bindings::make_native(state, |_this, args, state, ctx| {
        let mut bytes: Vec<u8> = Vec::new();
        if let Some(parts) = args.first().and_then(|v| v.as_object()) {
            if parts.is_array() {
                let len = parts
                    .get(js_string!("length"), ctx)?
                    .as_number()
                    .unwrap_or(0.0)
                    .max(0.0) as usize;
                for i in 0..len {
                    let part = parts.get(JsString::from(i.to_string()), ctx)?;
                    bytes.extend_from_slice(&part_bytes(&part, ctx)?);
                }
            }
        }
        let mut type_ = String::new();
        if let Some(options) = args.get(1).and_then(|v| v.as_object()) {
            let t = options.get(js_string!("type"), ctx)?;
            if !t.is_undefined() && !t.is_null() {
                type_ = sanitize_blob_type(&t.to_string(ctx)?.to_std_string_lossy());
            }
        }
        let obj = make_blob_object(Rc::new(bytes), type_, ctx, state)?;
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("Blob")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
    }
    let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    Ok(ctor)
}

/// The serialized origin a blob URL is minted under /
/// resolved against (M203): the document's origin, or
/// `"null"` for an opaque / absent document URL (Chrome's
/// `blob:null/<uuid>` shape). A sandboxed document without
/// `allow-same-origin` is opaque even though its URL has an
/// origin (the clipboard/storage rule).
fn blob_origin(state: &Rc<RefCell<HostState>>) -> String {
    let borrowed = state.borrow();
    let shared = borrowed.shared.borrow();
    if shared
        .sandbox
        .is_some_and(|flags| !flags.allow_same_origin)
    {
        return "null".to_string();
    }
    shared
        .document_url
        .as_deref()
        .and_then(|u| veyra_core::parse_url(u).ok())
        .filter(|u| matches!(u.scheme.as_str(), "http" | "https"))
        .map(|u| u.serialize_origin())
        .unwrap_or_else(|| "null".to_string())
}

/// The origin embedded in a `blob:<origin>/<uuid>` URL, or
/// `None` when the shape is not a minted blob URL.
fn blob_url_origin(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("blob:")?;
    let (origin, uuid) = rest.rsplit_once('/')?;
    if origin.is_empty() || uuid.is_empty() {
        return None;
    }
    Some(origin)
}

/// Mint a blob URL (M198): `blob:<origin>/<uuid>` registered
/// in the document's `blob_urls` map (per-tab; workers and
/// sandbox realms of the tab share it).
///
/// M203 (A200-M2/H8): the uuid is 122 bits from the OS
/// CSPRNG (`getrandom`, the crypto_bindings rule — the old
/// wall-clock/counter mix was predictable), and the registry
/// is capped by count and total bytes; beyond either cap
/// this errors and the binding throws `QuotaExceededError`.
pub(crate) fn create_object_url(
    state: &Rc<RefCell<HostState>>,
    blob: &BlobData,
) -> Result<String, String> {
    let origin = blob_origin(state);
    let borrowed = state.borrow();
    let mut shared = borrowed.shared.borrow_mut();
    if shared.blob_urls.len() >= crate::runtime::MAX_BLOB_URLS {
        return Err("URL.createObjectURL: too many live blob URLs".to_string());
    }
    if shared.blob_url_bytes.saturating_add(blob.bytes.len())
        > crate::runtime::MAX_BLOB_URL_BYTES
    {
        return Err("URL.createObjectURL: blob URL byte cap exceeded".to_string());
    }
    let counter = shared.next_blob_id;
    shared.next_blob_id += 1;
    let mut random = [0u8; 16];
    let uuid = match getrandom::fill(&mut random) {
        Ok(()) => crate::crypto_bindings::format_uuid_v4(&random),
        Err(_) => {
            // CSPRNG failure must not mint a guessable id
            // silently: fall back to clock+counter ONLY as a
            // last resort (the registry lookup + origin check
            // remain the boundary), never as the normal path.
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let hi = (nanos as u64) ^ counter.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let lo = ((nanos >> 64) as u64) ^ counter.wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
            format!(
                "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
                (hi >> 32) as u32,
                (hi >> 16) as u16,
                (hi & 0xfff) as u16,
                0x8000 | ((lo >> 48) as u16 & 0x3fff),
                lo & 0xffff_ffff_ffff
            )
        }
    };
    let url = format!("blob:{origin}/{uuid}");
    shared.blob_url_bytes += blob.bytes.len();
    shared
        .blob_urls
        .insert(url.clone(), (blob.bytes.clone(), blob.type_.clone()));
    Ok(url)
}

/// Revoke a blob URL (M198): removes the registry entry; an
/// unknown / already-revoked URL is a silent no-op (spec).
/// A fragment is stripped before lookup. M203 (A200-M2):
/// only the minting origin may revoke — a cross-origin
/// revoke is the same silent no-op.
pub(crate) fn revoke_object_url(state: &Rc<RefCell<HostState>>, url: &str) {
    let key = url.split('#').next().unwrap_or(url);
    if blob_url_origin(key) != Some(blob_origin(state).as_str()) {
        return;
    }
    let borrowed = state.borrow();
    let mut shared = borrowed.shared.borrow_mut();
    if let Some((bytes, _)) = shared.blob_urls.remove(key) {
        shared.blob_url_bytes = shared.blob_url_bytes.saturating_sub(bytes.len());
    }
}

/// Resolve a `blob:` URL against the document registry
/// (M198): `(bytes, MIME type)`, or `None` for an unknown /
/// revoked URL (the caller fails honestly). Fragment stripped.
/// M203 (A200-M2): the URL's embedded origin must equal the
/// resolving document's origin — the registry is shared by
/// every frame of the tab, so without this check a
/// cross-origin frame could fetch a blob the top document
/// minted (it only needed the URL string).
pub(crate) fn lookup_blob_url(
    state: &Rc<RefCell<HostState>>,
    url: &str,
) -> Option<(Rc<Vec<u8>>, String)> {
    let key = url.split('#').next().unwrap_or(url);
    if blob_url_origin(key) != Some(blob_origin(state).as_str()) {
        return None;
    }
    state
        .borrow()
        .shared
        .borrow()
        .blob_urls
        .get(key)
        .cloned()
}

/// Install the `Blob` global (called from `install_globals`).
pub(crate) fn install_blob(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let ctor = build_blob_constructor(ctx, state)?;
    ctx.global_object()
        .set(js_string!("Blob"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// File + FileList (M195)
// ---------------------------------------------------------------------------

/// `this` must be a `File` wrapper (BlobData with file meta).
fn this_file(this: &BoaValue) -> Result<SelectedFile, BoaError> {
    selected_file_of(this).ok_or_else(|| type_error("method called on a non-File object"))
}

/// Flatten Blob/File constructor parts to bytes (shared by
/// both constructors; a non-array parts argument contributes
/// nothing — the M83 Blob behaviour, kept).
fn parts_bytes(parts: Option<&BoaValue>, ctx: &mut Context) -> Result<Vec<u8>, BoaError> {
    let mut bytes: Vec<u8> = Vec::new();
    if let Some(parts) = parts.and_then(|v| v.as_object()) {
        if parts.is_array() {
            let len = parts
                .get(js_string!("length"), ctx)?
                .as_number()
                .unwrap_or(0.0)
                .max(0.0) as usize;
            for i in 0..len {
                let part = parts.get(JsString::from(i.to_string()), ctx)?;
                bytes.extend_from_slice(&part_bytes(&part, ctx)?);
            }
        }
    }
    Ok(bytes)
}

fn build_file_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    // Chains to the Blob prototype (installed first — the
    // install order in `install_globals` / worker globals).
    let blob_proto = get_from_refs(state, "__blob_proto", ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| JsError::new("Blob prototype not installed before File"))?;
    let proto = JsObject::from_proto_and_data(Some(blob_proto), ());

    let get = native_fn(ctx, "get name", 0, state, |this, _args, _state, _ctx| {
        Ok(js_str(&this_file(this)?.name))
    });
    define_accessor(&proto, "name", Some(get), None, ctx)?;

    let get = native_fn(
        ctx,
        "get lastModified",
        0,
        state,
        |this, _args, _state, _ctx| Ok(BoaValue::from(this_file(this)?.last_modified)),
    );
    define_accessor(&proto, "lastModified", Some(get), None, ctx)?;

    Ok(proto)
}

fn build_file_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let proto = build_file_proto(ctx, state)?;
    store_in_refs(state, "__file_proto", BoaValue::from(proto.clone()), ctx);

    let native = crate::bindings::make_native(state, |_this, args, state, ctx| {
        // WebIDL: `new File(parts, name, options?)` — parts
        // and name are required (Chrome throws TypeError).
        if args.len() < 2 {
            return Err(type_error(
                "Failed to construct 'File': 2 arguments required, but only 0 present.",
            ));
        }
        let bytes = parts_bytes(args.first(), ctx)?;
        let name = args[1].to_string(ctx)?.to_std_string_lossy();
        let mut type_ = String::new();
        let mut last_modified = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as f64)
            .unwrap_or(0.0);
        if let Some(options) = args.get(2).and_then(|v| v.as_object()) {
            let t = options.get(js_string!("type"), ctx)?;
            if !t.is_undefined() && !t.is_null() {
                type_ = sanitize_blob_type(&t.to_string(ctx)?.to_std_string_lossy());
            }
            let lm = options.get(js_string!("lastModified"), ctx)?;
            if let Some(n) = lm.as_number() {
                last_modified = n;
            }
            // `endings` is accepted-ignored (no line-ending
            // conversion — documented deviation).
        }
        let file = SelectedFile {
            name,
            type_,
            last_modified,
            bytes: std::sync::Arc::new(bytes),
            path: None,
        };
        Ok(BoaValue::from(make_file_object(&file, ctx, state)?))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("File")
        .length(2)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
    }
    let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    Ok(ctor)
}

/// Native data of one `FileList`: a snapshot of the input's
/// selected files at `input.files` read time. Plain Rust
/// data only, so the empty `Trace` impl is sound.
#[derive(Debug, Clone)]
pub(crate) struct FileListData {
    pub files: Vec<SelectedFile>,
}

unsafe impl Trace for FileListData {
    custom_trace!(this, _mark, {});
}

impl Finalize for FileListData {}

impl JsData for FileListData {}

/// The files behind a JS `FileList` value, if it is one (the
/// `input.files` setter).
pub(crate) fn file_list_of(value: &BoaValue) -> Option<Vec<SelectedFile>> {
    let obj = value.as_object()?;
    obj.downcast_ref::<FileListData>()
        .map(|d| d.files.clone())
}

fn this_file_list(this: &BoaValue) -> Result<Vec<SelectedFile>, BoaError> {
    file_list_of(this).ok_or_else(|| type_error("method called on a non-FileList object"))
}

fn build_file_list_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    let get = native_fn(ctx, "get length", 0, state, |this, _args, _state, _ctx| {
        Ok(BoaValue::from(this_file_list(this)?.len() as f64))
    });
    define_accessor(&proto, "length", Some(get), None, ctx)?;

    set_method(&proto, ctx, state, "item", 1, |this, args, state, ctx| {
        let files = this_file_list(this)?;
        let index = args.first().and_then(|v| v.as_number()).unwrap_or(0.0);
        if index < 0.0 || index >= files.len() as f64 {
            return Ok(BoaValue::null());
        }
        Ok(BoaValue::from(make_file_object(
            &files[index as usize],
            ctx,
            state,
        )?))
    });

    // Iterable (spec): yields the same File objects the index
    // properties hold — built as a JS array snapshot here.
    let iterator_fn = native_fn(
        ctx,
        "[Symbol.iterator]",
        0,
        state,
        |this, _args, state, ctx| {
            let files = this_file_list(this)?;
            let mut values = Vec::new();
            for file in &files {
                values.push(BoaValue::from(make_file_object(file, ctx, state)?));
            }
            let array = boa_engine::object::builtins::JsArray::from_iter(values, ctx);
            let array_obj = BoaValue::from(array).as_object().expect("array object");
            let iter = array_obj.get(JsSymbol::iterator(), ctx)?;
            let Some(func) = JsFunction::from_object(
                iter.as_object()
                    .ok_or_else(|| type_error("array iterator missing"))?,
            ) else {
                return Err(type_error("array iterator missing"));
            };
            func.call(&BoaValue::from(array_obj), &[], ctx)
        },
    );
    let _ = proto.set(
        JsSymbol::iterator(),
        BoaValue::from(iterator_fn),
        false,
        ctx,
    );

    Ok(proto)
}

/// Build a fresh `FileList` JS object over `files` (M195).
/// Index properties hold File objects built now; `item(i)`
/// and iteration build fresh wrappers over the same bytes
/// (identity across reads is NOT preserved — pinned
/// deviation).
pub(crate) fn make_file_list_object(
    files: Vec<SelectedFile>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__file_list_proto", ctx).and_then(|v| v.as_object())
    {
        Some(proto) => proto,
        None => return Err(type_error("FileList prototype not installed")),
    };
    let obj = ObjectInitializer::with_native_data_and_proto(
        FileListData {
            files: files.clone(),
        },
        proto,
        ctx,
    )
    .build();
    for (i, file) in files.iter().enumerate() {
        let file_obj = make_file_object(file, ctx, state)?;
        let _ = define_data(
            &obj,
            &i.to_string(),
            BoaValue::from(file_obj),
            true,
            true,
            false,
            ctx,
        );
    }
    Ok(obj)
}

/// Install the `File` + `FileList` globals (M195; called
/// after `install_blob` in window and worker scope — File is
/// `[Exposed=(Window,Worker)]`).
pub(crate) fn install_file(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let ctor = build_file_constructor(ctx, state)?;
    ctx.global_object()
        .set(js_string!("File"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    let list_proto = build_file_list_proto(ctx, state)?;
    store_in_refs(
        state,
        "__file_list_proto",
        BoaValue::from(list_proto.clone()),
        ctx,
    );
    let list_ctor =
        crate::bindings::build_abstract_constructor(ctx, state, "FileList", &list_proto)?;
    ctx.global_object()
        .set(js_string!("FileList"), list_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pure-Rust tests (M83 follow-up): `sanitize_blob_type`
    /// takes only `&str` — no Boa runtime is started here, so
    /// these run in the stub battery too and prove the helper
    /// is directly testable / reusable by Rust-side subsystems.
    #[test]
    fn sanitize_blob_type_cases() {
        assert_eq!(sanitize_blob_type("TEXT/PLAIN"), "text/plain");
        assert_eq!(
            sanitize_blob_type("text/html; charset=utf-8"),
            "text/html; charset=utf-8"
        );
        // Non-ASCII / controls are stripped.
        assert_eq!(sanitize_blob_type("text/plain\u{7f}"), "text/plain");
        assert_eq!(sanitize_blob_type("a\tb\nc"), "abc");
        assert_eq!(sanitize_blob_type(""), "");
    }
}
