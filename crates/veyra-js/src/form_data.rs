//! `FormData` (M83) — entries, iteration, the `FormData(form)`
//! constructor, and the `multipart/form-data` encoder used by
//! `fetch` / XHR bodies.
//!
//! Design (plan §2.3): entries are an ordered
//! `Vec<(String, FormDataEntry)>` behind an `Rc<RefCell<...>>`
//! (the XHR-state shape — the JS object holds the `Rc`, so
//! methods mutate through it). Duplicate names are kept
//! (`get` returns the first, `getAll` returns all — spec).
//! `FormData(form, submitter?)` reuses M66's `form_controls` /
//! `collect_form_entries` (`form.rs`) — no second field
//! walker. M195: file inputs yield File entries (one per
//! selected file, one empty File when unselected);
//! `<select multiple>` yields one entry per selected option.
//!
//! Multipart boundary (plan §0.2): NO `rand` / `uuid` dep —
//! uniqueness, not cryptographic randomness: a process-wide
//! atomic counter + system-time nanos + pid, e.g.
//! `----VeyraFormBoundary<counter>-<nanos>-<pid>`. Never claim
//! it is a CSPRNG output.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsValue as BoaValue,
};
use boa_engine::object::{
    builtins::{JsArray, JsFunction},
    FunctionObjectBuilder, ObjectInitializer,
};
use boa_engine::symbol::JsSymbol;
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use crate::bindings::{
    arg_string, get_from_refs, js_bool, js_str, native_fn, set_method, store_in_refs, this_node,
    type_error,
};
use crate::blob_bindings::{blob_of, make_blob_object, make_file_object, BlobData};
use crate::form::{collect_form_entries, is_submit_control, tag_of};
use crate::runtime::{boa_error_to_js, HostState, JsError, SelectedFile};

/// One entry value: text, or a blob with an optional filename.
#[derive(Debug, Clone)]
pub(crate) enum FormDataEntry {
    Text(String),
    Blob(Rc<BlobData>, Option<String>),
}

/// Mutable state of one `FormData` instance: ordered entries
/// (duplicates kept). Plain Rust data only, so the empty
/// `Trace` impl is sound.
#[derive(Debug)]
pub(crate) struct FormDataData {
    pub entries: Rc<RefCell<Vec<(String, FormDataEntry)>>>,
}

unsafe impl Trace for FormDataData {
    custom_trace!(this, _mark, {});
}

impl Finalize for FormDataData {}

impl JsData for FormDataData {}

/// `this` must be a `FormData` wrapper.
fn this_form_data(this: &BoaValue) -> Result<Rc<RefCell<Vec<(String, FormDataEntry)>>>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-FormData object"));
    };
    let Some(data) = obj.downcast_ref::<FormDataData>() else {
        return Err(type_error("method called on a non-FormData object"));
    };
    Ok(data.entries.clone())
}

/// The entries of a `FormData` value, if it is one (for the
/// fetch/XHR body wiring). The caller serializes them.
pub(crate) fn form_data_of(
    value: &BoaValue,
) -> Option<Rc<RefCell<Vec<(String, FormDataEntry)>>>> {
    let obj = value.as_object()?;
    obj.downcast_ref::<FormDataData>()
        .map(|d| d.entries.clone())
}

/// Build a fresh `FormData` JS object around shared entries.
pub(crate) fn make_form_data_object(
    entries: Rc<RefCell<Vec<(String, FormDataEntry)>>>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__form_data_proto", ctx).and_then(|v| v.as_object()) {
        Some(proto) => proto,
        None => return Err(type_error("FormData prototype not installed")),
    };
    Ok(ObjectInitializer::with_native_data_and_proto(
        FormDataData { entries },
        proto,
        ctx,
    )
    .build())
}

/// Convert one JS value to a `FormData` entry value: a `Blob`
/// stays a blob (with the optional filename), anything else
/// stringifies (WebIDL `USVString or Blob`).
fn entry_value(value: &BoaValue, filename: Option<String>, ctx: &mut Context) -> FormDataEntry {
    match blob_of(value) {
        // M195: a File's own name is the default filename
        // (spec); an explicit filename argument wins.
        Some(blob) => {
            let filename = filename.or_else(|| blob.file.as_ref().map(|(n, _)| n.clone()));
            FormDataEntry::Blob(Rc::new(blob), filename)
        }
        None => FormDataEntry::Text(
            value
                .to_string(ctx)
                .map(|s| s.to_std_string_lossy())
                .unwrap_or_default(),
        ),
    }
}

/// The JS value of one entry (a string, or a fresh `Blob` /
/// `File` object sharing the entry's bytes — M195: an entry
/// with file metadata reads back as a real `File`).
fn entry_js_value(
    entry: &FormDataEntry,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<BoaValue, BoaError> {
    match entry {
        FormDataEntry::Text(s) => Ok(js_str(s)),
        FormDataEntry::Blob(blob, filename) => match &blob.file {
            Some((name, last_modified)) => Ok(BoaValue::from(make_file_object(
                &SelectedFile {
                    // An explicit filename argument renames
                    // the File on read-back (spec append/set).
                    name: filename.clone().unwrap_or_else(|| name.clone()),
                    type_: blob.type_.clone(),
                    last_modified: *last_modified,
                    path: None,
                    bytes: std::sync::Arc::new(blob.bytes.as_ref().clone()),
                },
                ctx,
                state,
            )?)),
            None => Ok(BoaValue::from(make_blob_object(
                blob.bytes.clone(),
                blob.type_.clone(),
                ctx,
                state,
            )?)),
        },
    }
}

// ---------------------------------------------------------------------------
// Multipart encoding
// ---------------------------------------------------------------------------

/// Process-wide counter for multipart boundaries (plan §0.2).
static BOUNDARY_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A multipart boundary: uniqueness from a process-wide counter
/// + system-time nanos + pid (std-only — no `rand` dep). This
/// is NOT cryptographic randomness and is never claimed to be.
fn new_boundary() -> String {
    let counter = BOUNDARY_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("----VeyraFormBoundary{counter}-{nanos}-{}", std::process::id())
}

/// Encode entries as `multipart/form-data`, returning the bytes
/// and the boundary (the caller sets the `Content-Type` header).
/// Per part: `Content-Disposition: form-data; name="..."` (+
/// `; filename="..."` for blobs) and `Content-Type` for blob
/// parts (the blob's type, or `application/octet-stream` when
/// empty — spec). Non-ASCII names are sent as-is (documented;
/// RFC 7578 encoding is Tier 2).
pub(crate) fn encode_multipart(
    entries: &[(String, FormDataEntry)],
) -> (Vec<u8>, String) {
    let boundary = new_boundary();
    let mut out = Vec::new();
    for (name, entry) in entries {
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        match entry {
            FormDataEntry::Text(value) => {
                out.extend_from_slice(
                    format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
                );
                out.extend_from_slice(value.as_bytes());
            }
            FormDataEntry::Blob(blob, filename) => {
                let filename = filename.clone().unwrap_or_else(|| "blob".to_string());
                let content_type = if blob.type_.is_empty() {
                    "application/octet-stream".to_string()
                } else {
                    blob.type_.clone()
                };
                out.extend_from_slice(
                    format!(
                        "Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n"
                    )
                    .as_bytes(),
                );
                out.extend_from_slice(&blob.bytes);
            }
        }
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (out, boundary)
}

// ---------------------------------------------------------------------------
// Iteration
// ---------------------------------------------------------------------------

/// Native data of a FormData iterator: the shared entries + a
/// cursor + which view it yields (0 keys, 1 values, 2 entries).
#[derive(Debug)]
struct FormDataIteratorData {
    entries: Rc<RefCell<Vec<(String, FormDataEntry)>>>,
    index: Rc<Cell<usize>>,
    kind: u8,
}

unsafe impl Trace for FormDataIteratorData {
    custom_trace!(this, _mark, {});
}

impl Finalize for FormDataIteratorData {}

impl JsData for FormDataIteratorData {}

fn make_form_data_iterator(
    entries: &Rc<RefCell<Vec<(String, FormDataEntry)>>>,
    kind: u8,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__form_data_iterator_proto", ctx)
        .and_then(|v| v.as_object())
    {
        Some(proto) => proto,
        None => return Err(type_error("FormData iterator prototype not installed")),
    };
    Ok(ObjectInitializer::with_native_data_and_proto(
        FormDataIteratorData {
            entries: entries.clone(),
            index: Rc::new(Cell::new(0)),
            kind,
        },
        proto,
        ctx,
    )
    .build())
}

fn build_form_data_iterator_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    set_method(&proto, ctx, state, "next", 0, |this, _args, state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("next called on a non-iterator"));
        };
        let Some(data) = obj.downcast_ref::<FormDataIteratorData>() else {
            return Err(type_error("next called on a non-iterator"));
        };
        let entries = data.entries.borrow();
        let i = data.index.get();
        let result = ObjectInitializer::new(ctx).build();
        if i >= entries.len() {
            let _ = result.set(js_string!("value"), BoaValue::undefined(), false, ctx);
            let _ = result.set(js_string!("done"), js_bool(true), false, ctx);
            return Ok(BoaValue::from(result));
        }
        let (k, v) = &entries[i];
        data.index.set(i + 1);
        let value = match data.kind {
            0 => js_str(k),
            1 => entry_js_value(v, ctx, state)?,
            _ => BoaValue::from(JsArray::from_iter(
                [js_str(k), entry_js_value(v, ctx, state)?],
                ctx,
            )),
        };
        let _ = result.set(js_string!("value"), value, false, ctx);
        let _ = result.set(js_string!("done"), js_bool(false), false, ctx);
        Ok(BoaValue::from(result))
    });
    // Iterators are themselves iterable: `[Symbol.iterator]`
    // returns `this` (spec) — without it, spread / `for...of`
    // over `keys()` / `values()` / `entries()` throws "not
    // iterable".
    let iterator_fn = native_fn(ctx, "[Symbol.iterator]", 0, state, |this, _args, _state, _ctx| {
        Ok(this.clone())
    });
    let _ = proto.set(
        JsSymbol::iterator(),
        BoaValue::from(iterator_fn),
        false,
        ctx,
    );
    Ok(proto)
}

// ---------------------------------------------------------------------------
// Prototype + constructor
// ---------------------------------------------------------------------------

fn build_form_data_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    set_method(&proto, ctx, state, "append", 2, |this, args, _state, ctx| {
        let entries = this_form_data(this)?;
        let name = arg_string(args, 0, ctx)?;
        let value = args
            .get(1)
            .cloned()
            .unwrap_or(BoaValue::undefined());
        let filename = match args.get(2) {
            Some(v) if !v.is_undefined() && !v.is_null() => {
                Some(v.to_string(ctx)?.to_std_string_lossy())
            }
            _ => None,
        };
        entries
            .borrow_mut()
            .push((name, entry_value(&value, filename, ctx)));
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "delete", 1, |this, args, _state, ctx| {
        let entries = this_form_data(this)?;
        let name = arg_string(args, 0, ctx)?;
        entries.borrow_mut().retain(|(k, _)| k != &name);
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "get", 1, |this, args, state, ctx| {
        let entries = this_form_data(this)?;
        let name = arg_string(args, 0, ctx)?;
        for (k, v) in entries.borrow().iter() {
            if k == &name {
                return entry_js_value(v, ctx, state);
            }
        }
        Ok(BoaValue::null())
    });

    set_method(&proto, ctx, state, "getAll", 1, |this, args, state, ctx| {
        let entries = this_form_data(this)?;
        let name = arg_string(args, 0, ctx)?;
        let mut values = Vec::new();
        for (k, v) in entries.borrow().iter() {
            if k == &name {
                values.push(entry_js_value(v, ctx, state)?);
            }
        }
        Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
    });

    set_method(&proto, ctx, state, "has", 1, |this, args, _state, ctx| {
        let entries = this_form_data(this)?;
        let name = arg_string(args, 0, ctx)?;
        let borrowed = entries.borrow();
        let found = borrowed.iter().any(|(k, _)| k == &name);
        Ok(js_bool(found))
    });

    set_method(&proto, ctx, state, "set", 2, |this, args, _state, ctx| {
        let entries = this_form_data(this)?;
        let name = arg_string(args, 0, ctx)?;
        let value = args
            .get(1)
            .cloned()
            .unwrap_or(BoaValue::undefined());
        let filename = match args.get(2) {
            Some(v) if !v.is_undefined() && !v.is_null() => {
                Some(v.to_string(ctx)?.to_std_string_lossy())
            }
            _ => None,
        };
        let entry = entry_value(&value, filename, ctx);
        let mut list = entries.borrow_mut();
        let mut found = false;
        list.retain(|(k, _)| {
            if k == &name {
                if found {
                    return false;
                }
                found = true;
            }
            true
        });
        if found {
            for (k, v) in list.iter_mut() {
                if k == &name {
                    *v = entry;
                    break;
                }
            }
        } else {
            list.push((name, entry));
        }
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "keys", 0, |this, _args, state, ctx| {
        let entries = this_form_data(this)?;
        Ok(BoaValue::from(make_form_data_iterator(
            &entries, 0, ctx, state,
        )?))
    });

    set_method(&proto, ctx, state, "values", 0, |this, _args, state, ctx| {
        let entries = this_form_data(this)?;
        Ok(BoaValue::from(make_form_data_iterator(
            &entries, 1, ctx, state,
        )?))
    });

    set_method(&proto, ctx, state, "entries", 0, |this, _args, state, ctx| {
        let entries = this_form_data(this)?;
        Ok(BoaValue::from(make_form_data_iterator(
            &entries, 2, ctx, state,
        )?))
    });

    set_method(
        &proto,
        ctx,
        state,
        "forEach",
        1,
        |this, args, state, ctx| {
            let entries = this_form_data(this)?;
            let Some(callback) = args.first().and_then(|v| v.as_object()) else {
                return Err(type_error("FormData.forEach requires a callback"));
            };
            let Some(func) = JsFunction::from_object(callback) else {
                return Err(type_error("FormData.forEach requires a callback"));
            };
            let this_arg = args
                .get(1)
                .cloned()
                .unwrap_or(BoaValue::undefined());
            let snapshot: Vec<(String, FormDataEntry)> = entries.borrow().clone();
            let form_obj = BoaValue::from(
                this.as_object()
                    .unwrap_or_else(|| JsObject::with_object_proto(ctx.intrinsics())),
            );
            for (k, v) in &snapshot {
                let value = entry_js_value(v, ctx, state)?;
                func.call(&this_arg, &[value, js_str(k), form_obj.clone()], ctx)?;
            }
            Ok(BoaValue::undefined())
        },
    );

    // `for...of` / spread: `Symbol.iterator` is `entries()`.
    let iterator_fn = native_fn(ctx, "[Symbol.iterator]", 0, state, |this, _args, state, ctx| {
        let entries = this_form_data(this)?;
        Ok(BoaValue::from(make_form_data_iterator(
            &entries, 2, ctx, state,
        )?))
    });
    let _ = proto.set(
        JsSymbol::iterator(),
        BoaValue::from(iterator_fn),
        false,
        ctx,
    );

    Ok(proto)
}

fn build_form_data_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let proto = build_form_data_proto(ctx, state)?;
    store_in_refs(state, "__form_data_proto", BoaValue::from(proto.clone()), ctx);
    let iter_proto = build_form_data_iterator_proto(ctx, state)?;
    store_in_refs(
        state,
        "__form_data_iterator_proto",
        BoaValue::from(iter_proto),
        ctx,
    );

    let native = crate::bindings::make_native(state, |_this, args, state, ctx| {
        let mut entries: Vec<(String, FormDataEntry)> = Vec::new();
        if let Some(form_arg) = args.first() {
            if !form_arg.is_undefined() && !form_arg.is_null() {
                let form_node = this_node(form_arg).map_err(|_| {
                    type_error("FormData constructor: first argument is not a form element")
                })?;
                if tag_of(&form_node).as_deref() != Some("form") {
                    return Err(type_error(
                        "FormData constructor: first argument is not a form element",
                    ));
                }
                // The submitter must be a submit button (XHR
                // research note §4 — `TypeError` otherwise).
                let submitter = match args.get(1) {
                    Some(v) if !v.is_undefined() && !v.is_null() => {
                        let node = this_node(v).map_err(|_| {
                            type_error("FormData constructor: submitter is not an element")
                        })?;
                        if !is_submit_control(&node) {
                            return Err(type_error(
                                "FormData constructor: submitter is not a submit button",
                            ));
                        }
                        Some(node)
                    }
                    _ => None,
                };
                entries = collect_form_entries(&form_node, submitter.as_ref(), state);
            }
        }
        let obj = make_form_data_object(Rc::new(RefCell::new(entries)), ctx, state)?;
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("FormData")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
    }
    let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    Ok(ctor)
}

/// Install the `FormData` global (called from `install_globals`).
pub(crate) fn install_form_data(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let ctor = build_form_data_constructor(ctx, state)?;
    ctx.global_object()
        .set(js_string!("FormData"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pure-Rust tests (M83 follow-up): `encode_multipart`
    /// takes only `&[(String, FormDataEntry)]` — no Boa runtime
    /// is started here, so these run in the stub battery too
    /// and prove the helper is directly testable / reusable by
    /// Rust-side subsystems. The boundary is nondeterministic
    /// (counter + nanos + pid), so tests assert on structure,
    /// not on the boundary string itself.
    #[test]
    fn encode_multipart_text_entries() {
        let entries = vec![
            ("name".to_string(), FormDataEntry::Text("el".to_string())),
            ("age".to_string(), FormDataEntry::Text("22".to_string())),
        ];
        let (bytes, boundary) = encode_multipart(&entries);
        let body = String::from_utf8(bytes).unwrap();
        assert!(boundary.starts_with("----VeyraFormBoundary"));
        assert!(body.starts_with(&format!("--{boundary}\r\n")));
        assert!(body.contains("Content-Disposition: form-data; name=\"name\"\r\n\r\nel\r\n"));
        assert!(body.contains("Content-Disposition: form-data; name=\"age\"\r\n\r\n22\r\n"));
        assert!(body.ends_with(&format!("--{boundary}--\r\n")));
    }

    #[test]
    fn encode_multipart_blob_entry() {
        let blob = Rc::new(BlobData {
            bytes: Rc::new(b"hello".to_vec()),
            type_: "text/plain".to_string(),
            file: None,
            path: None,
        });
        let entries = vec![(
            "file".to_string(),
            FormDataEntry::Blob(blob, Some("a.txt".to_string())),
        )];
        let (bytes, boundary) = encode_multipart(&entries);
        let body = String::from_utf8(bytes).unwrap();
        assert!(body.contains(
            "Content-Disposition: form-data; name=\"file\"; filename=\"a.txt\"\r\nContent-Type: text/plain\r\n\r\nhello\r\n",
        ));
        assert!(body.ends_with(&format!("--{boundary}--\r\n")));
    }

    #[test]
    fn encode_multipart_blob_defaults() {
        // No filename → `"blob"`; empty type →
        // `application/octet-stream` (spec).
        let blob = Rc::new(BlobData {
            bytes: Rc::new(vec![0, 1, 2]),
            type_: String::new(),
            file: None,
            path: None,
        });
        let entries = vec![("f".to_string(), FormDataEntry::Blob(blob, None))];
        let (bytes, _) = encode_multipart(&entries);
        let body = String::from_utf8_lossy(&bytes);
        assert!(body.contains("filename=\"blob\""));
        assert!(body.contains("Content-Type: application/octet-stream"));
    }
}
