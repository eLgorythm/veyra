//! `DataTransfer` Tier 1 + `atob`/`btoa` (M195).
//!
//! Why now: Playwright's `setInputFiles` does NOT use CDP
//! `DOM.setFileInputFiles` — its injected script decodes the
//! payload with `atob`, builds `File`s, adds them to a
//! `new DataTransfer()`, and assigns `input.files =
//! dt.files`. Without these three pieces the standard
//! Playwright upload path cannot run at all (gate finding,
//! dashboard issue 159). Drag-and-drop events, `showOpenFilePicker`
//! and the file-chooser intercept stay out of scope — this is
//! the programmatic store only: `items.add(file|string)`,
//! `files`, `types`, `getData`/`setData`/`clearData`,
//! `dropEffect`/`effectAllowed` (stored, never negotiated).

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue,
};
use boa_engine::object::{
    builtins::{JsArray, JsFunction},
    FunctionObjectBuilder, ObjectInitializer,
};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use crate::bindings::{
    arg_string, define_accessor, define_data, get_from_refs, js_bool, js_str, native_fn,
    set_method, store_in_refs, throw_dom_exception, type_error,
};
use crate::blob_bindings::{make_file_list_object, selected_file_of};
use crate::runtime::{boa_error_to_js, HostState, JsError, SelectedFile};

#[derive(Debug, Clone)]
enum DtItem {
    File(SelectedFile),
    Text { type_: String, data: String },
}

impl DtItem {
    fn kind(&self) -> &'static str {
        match self {
            DtItem::File(_) => "file",
            DtItem::Text { .. } => "string",
        }
    }
    fn type_(&self) -> &str {
        match self {
            DtItem::File(f) => &f.type_,
            DtItem::Text { type_, .. } => type_,
        }
    }
}

/// Mutable state of one `DataTransfer` (shared with its
/// `items` list object through the same `Rc`).
#[derive(Debug)]
pub(crate) struct DataTransferData {
    items: Rc<RefCell<Vec<DtItem>>>,
    drop_effect: Rc<RefCell<String>>,
    effect_allowed: Rc<RefCell<String>>,
}

unsafe impl Trace for DataTransferData {
    custom_trace!(this, _mark, {});
}
impl Finalize for DataTransferData {}
impl JsData for DataTransferData {}

#[derive(Debug)]
struct DtItemListData {
    items: Rc<RefCell<Vec<DtItem>>>,
}

unsafe impl Trace for DtItemListData {
    custom_trace!(this, _mark, {});
}
impl Finalize for DtItemListData {}
impl JsData for DtItemListData {}

#[derive(Debug)]
struct DtItemData {
    item: DtItem,
}

unsafe impl Trace for DtItemData {
    custom_trace!(this, _mark, {});
}
impl Finalize for DtItemData {}
impl JsData for DtItemData {}

fn this_dt(this: &BoaValue) -> Result<Rc<RefCell<Vec<DtItem>>>, BoaError> {
    let obj = this
        .as_object()
        .ok_or_else(|| type_error("method called on a non-DataTransfer object"))?;
    let data = obj
        .downcast_ref::<DataTransferData>()
        .ok_or_else(|| type_error("method called on a non-DataTransfer object"))?;
    Ok(data.items.clone())
}

fn make_item_object(
    item: &DtItem,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = get_from_refs(state, "__data_transfer_item_proto", ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("DataTransferItem prototype not installed"))?;
    Ok(ObjectInitializer::with_native_data_and_proto(
        DtItemData { item: item.clone() },
        proto,
        ctx,
    )
    .build())
}

fn make_item_list_object(
    items: Rc<RefCell<Vec<DtItem>>>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = get_from_refs(state, "__data_transfer_item_list_proto", ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("DataTransferItemList prototype not installed"))?;
    let obj = ObjectInitializer::with_native_data_and_proto(
        DtItemListData {
            items: items.clone(),
        },
        proto,
        ctx,
    )
    .build();
    // Index properties are a snapshot at access time (the
    // FileList shape); `length`/`add` stay live through the Rc.
    let snapshot: Vec<DtItem> = items.borrow().clone();
    for (i, item) in snapshot.iter().enumerate() {
        let item_obj = make_item_object(item, ctx, state)?;
        let _ = define_data(&obj, &i.to_string(), BoaValue::from(item_obj), true, true, false, ctx);
    }
    Ok(obj)
}

fn build_dt_item_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    let this_item = |this: &BoaValue| -> Result<DtItem, BoaError> {
        let obj = this
            .as_object()
            .ok_or_else(|| type_error("method called on a non-DataTransferItem object"))?;
        let data = obj
            .downcast_ref::<DtItemData>()
            .ok_or_else(|| type_error("method called on a non-DataTransferItem object"))?;
        Ok(data.item.clone())
    };
    let get = native_fn(ctx, "get kind", 0, state, move |this, _args, _state, _ctx| {
        Ok(js_str(this_item(this)?.kind()))
    });
    define_accessor(&proto, "kind", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get type", 0, state, move |this, _args, _state, _ctx| {
        Ok(js_str(this_item(this)?.type_()))
    });
    define_accessor(&proto, "type", Some(get), None, ctx)?;
    set_method(&proto, ctx, state, "getAsFile", 0, move |this, _args, state, ctx| {
        match this_item(this)? {
            DtItem::File(file) => Ok(BoaValue::from(
                crate::blob_bindings::make_file_object(&file, ctx, state)?,
            )),
            DtItem::Text { .. } => Ok(BoaValue::null()),
        }
    });
    set_method(
        &proto,
        ctx,
        state,
        "getAsString",
        1,
        move |this, args, _state, ctx| {
            if let DtItem::Text { data, .. } = this_item(this)? {
                if let Some(func) = args
                    .first()
                    .and_then(|v| v.as_object())
                    .and_then(JsFunction::from_object)
                {
                    // Spec queues a task; Tier 1 calls back
                    // synchronously (pinned deviation).
                    func.call(&BoaValue::undefined(), &[js_str(&data)], ctx)?;
                }
            }
            Ok(BoaValue::undefined())
        },
    );
    Ok(proto)
}

fn build_dt_item_list_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    let this_items = |this: &BoaValue| -> Result<Rc<RefCell<Vec<DtItem>>>, BoaError> {
        let obj = this
            .as_object()
            .ok_or_else(|| type_error("method called on a non-DataTransferItemList object"))?;
        let data = obj
            .downcast_ref::<DtItemListData>()
            .ok_or_else(|| type_error("method called on a non-DataTransferItemList object"))?;
        Ok(data.items.clone())
    };
    let get = native_fn(ctx, "get length", 0, state, move |this, _args, _s, _c| {
        Ok(BoaValue::from(this_items(this)?.borrow().len() as f64))
    });
    define_accessor(&proto, "length", Some(get), None, ctx)?;
    set_method(&proto, ctx, state, "add", 2, move |this, args, state, ctx| {
        let items = this_items(this)?;
        let first = args.first().cloned().unwrap_or(BoaValue::undefined());
        if let Some(file) = selected_file_of(&first) {
            let item = DtItem::File(file);
            items.borrow_mut().push(item.clone());
            return Ok(BoaValue::from(make_item_object(&item, ctx, state)?));
        }
        // `add(data, type)` string form.
        let data = first.to_string(ctx)?.to_std_string_lossy();
        let type_ = arg_string(args, 1, ctx)?.to_ascii_lowercase();
        if type_.is_empty() {
            return Err(type_error(
                "Failed to execute 'add' on 'DataTransferItemList': The type argument is required for string data.",
            ));
        }
        let mut list = items.borrow_mut();
        if list
            .iter()
            .any(|i| i.kind() == "string" && i.type_() == type_)
        {
            return Err(throw_dom_exception(
                ctx,
                "NotSupportedError",
                "Failed to execute 'add' on 'DataTransferItemList': An item already exists for type.",
            ));
        }
        let item = DtItem::Text { type_, data };
        list.push(item.clone());
        drop(list);
        Ok(BoaValue::from(make_item_object(&item, ctx, state)?))
    });
    set_method(&proto, ctx, state, "remove", 1, move |this, args, _s, _c| {
        let items = this_items(this)?;
        let index = args.first().and_then(|v| v.as_number()).unwrap_or(-1.0);
        let mut list = items.borrow_mut();
        if index >= 0.0 && (index as usize) < list.len() {
            list.remove(index as usize);
        }
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "clear", 0, move |this, _args, _s, _c| {
        this_items(this)?.borrow_mut().clear();
        Ok(BoaValue::undefined())
    });
    Ok(proto)
}

fn build_dt_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    let get = native_fn(ctx, "get items", 0, state, |this, _args, state, ctx| {
        Ok(BoaValue::from(make_item_list_object(
            this_dt(this)?,
            ctx,
            state,
        )?))
    });
    define_accessor(&proto, "items", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get files", 0, state, |this, _args, state, ctx| {
        let files: Vec<SelectedFile> = this_dt(this)?
            .borrow()
            .iter()
            .filter_map(|i| match i {
                DtItem::File(f) => Some(f.clone()),
                DtItem::Text { .. } => None,
            })
            .collect();
        Ok(BoaValue::from(make_file_list_object(files, ctx, state)?))
    });
    define_accessor(&proto, "files", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get types", 0, state, |this, _args, _state, ctx| {
        let mut types: Vec<BoaValue> = Vec::new();
        let mut has_file = false;
        for item in this_dt(this)?.borrow().iter() {
            match item {
                DtItem::File(_) => has_file = true,
                DtItem::Text { type_, .. } => types.push(js_str(type_)),
            }
        }
        if has_file {
            types.push(js_str("Files"));
        }
        Ok(BoaValue::from(JsArray::from_iter(types, ctx)))
    });
    define_accessor(&proto, "types", Some(get), None, ctx)?;

    set_method(&proto, ctx, state, "getData", 1, |this, args, _state, ctx| {
        let format = normalize_format(&arg_string(args, 0, ctx)?);
        for item in this_dt(this)?.borrow().iter() {
            if let DtItem::Text { type_, data } = item {
                if *type_ == format {
                    return Ok(js_str(data));
                }
            }
        }
        Ok(js_str(""))
    });
    set_method(&proto, ctx, state, "setData", 2, |this, args, _state, ctx| {
        let format = normalize_format(&arg_string(args, 0, ctx)?);
        let data = arg_string(args, 1, ctx)?;
        let items = this_dt(this)?;
        let mut list = items.borrow_mut();
        list.retain(|i| !(i.kind() == "string" && i.type_() == format));
        list.push(DtItem::Text {
            type_: format,
            data,
        });
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "clearData", 0, |this, args, _state, ctx| {
        let items = this_dt(this)?;
        match args.first() {
            Some(v) if !v.is_undefined() && !v.is_null() => {
                let format = normalize_format(&v.to_string(ctx)?.to_std_string_lossy());
                items
                    .borrow_mut()
                    .retain(|i| !(i.kind() == "string" && i.type_() == format));
            }
            _ => items
                .borrow_mut()
                .retain(|i| i.kind() != "string"),
        }
        Ok(BoaValue::undefined())
    });

    // dropEffect / effectAllowed: stored strings, validated
    // against the spec enumerations (invalid values ignored).
    for (prop, valid, default) in [
        ("dropEffect", &["none", "copy", "link", "move"][..], "none"),
        (
            "effectAllowed",
            &[
                "none",
                "copy",
                "copyLink",
                "copyMove",
                "link",
                "linkMove",
                "move",
                "all",
                "uninitialized",
            ][..],
            "uninitialized",
        ),
    ] {
        let _ = default;
        let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _a, _s, _c| {
            let obj = this
                .as_object()
                .ok_or_else(|| type_error("method called on a non-DataTransfer object"))?;
            let data = obj
                .downcast_ref::<DataTransferData>()
                .ok_or_else(|| type_error("method called on a non-DataTransfer object"))?;
            let cell = if prop == "dropEffect" {
                data.drop_effect.clone()
            } else {
                data.effect_allowed.clone()
            };
            let value = cell.borrow().clone();
            Ok(js_str(&value))
        });
        let set = native_fn(ctx, &format!("set {prop}"), 1, state, move |this, args, _s, ctx| {
            let value = arg_string(args, 0, ctx)?;
            if !valid.contains(&value.as_str()) {
                return Ok(BoaValue::undefined());
            }
            let obj = this
                .as_object()
                .ok_or_else(|| type_error("method called on a non-DataTransfer object"))?;
            let data = obj
                .downcast_ref::<DataTransferData>()
                .ok_or_else(|| type_error("method called on a non-DataTransfer object"))?;
            let cell = if prop == "dropEffect" {
                data.drop_effect.clone()
            } else {
                data.effect_allowed.clone()
            };
            *cell.borrow_mut() = value;
            Ok(BoaValue::undefined())
        });
        define_accessor(&proto, prop, Some(get), Some(set), ctx)?;
    }

    Ok(proto)
}

/// `text` → `text/plain`, `url` → `text/uri-list`, else
/// lowercased (spec format normalization).
fn normalize_format(format: &str) -> String {
    match format.to_ascii_lowercase().as_str() {
        "text" => "text/plain".to_string(),
        "url" => "text/uri-list".to_string(),
        other => other.to_string(),
    }
}

/// Install `DataTransfer` + `DataTransferItem` +
/// `DataTransferItemList` (window only, M195).
pub(crate) fn install_data_transfer(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let item_proto = build_dt_item_proto(ctx, state)?;
    store_in_refs(
        state,
        "__data_transfer_item_proto",
        BoaValue::from(item_proto.clone()),
        ctx,
    );
    let list_proto = build_dt_item_list_proto(ctx, state)?;
    store_in_refs(
        state,
        "__data_transfer_item_list_proto",
        BoaValue::from(list_proto.clone()),
        ctx,
    );
    let proto = build_dt_proto(ctx, state)?;
    store_in_refs(
        state,
        "__data_transfer_proto",
        BoaValue::from(proto.clone()),
        ctx,
    );

    let native = crate::bindings::make_native(state, |_this, _args, state, ctx| {
        let proto = get_from_refs(state, "__data_transfer_proto", ctx)
            .and_then(|v| v.as_object())
            .ok_or_else(|| type_error("DataTransfer prototype not installed"))?;
        Ok(BoaValue::from(
            ObjectInitializer::with_native_data_and_proto(
                DataTransferData {
                    items: Rc::new(RefCell::new(Vec::new())),
                    drop_effect: Rc::new(RefCell::new("none".to_string())),
                    effect_allowed: Rc::new(RefCell::new("uninitialized".to_string())),
                },
                proto,
                ctx,
            )
            .build(),
        ))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("DataTransfer")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
    }
    let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    ctx.global_object()
        .set(js_string!("DataTransfer"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    for (name, item_proto_ref) in [
        ("DataTransferItem", &item_proto),
        ("DataTransferItemList", &list_proto),
    ] {
        let abstract_ctor =
            crate::bindings::build_abstract_constructor(ctx, state, name, item_proto_ref)?;
        ctx.global_object()
            .set(JsString::from(name), abstract_ctor, false, ctx)
            .map_err(|e| boa_error_to_js(&e, None))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// atob / btoa (M195 — Playwright's injected upload script
// decodes its payload with atob; both are [Exposed=*])
// ---------------------------------------------------------------------------

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn b64_decode(input: &str) -> Option<Vec<u8>> {
    // Forgiving-base64 (infra): strip ASCII whitespace, then
    // validate padding/length.
    let cleaned: Vec<u8> = input
        .bytes()
        .filter(|b| !matches!(b, b'\t' | b'\n' | b'\x0c' | b'\r' | b' '))
        .collect();
    if cleaned.len() % 4 == 1 {
        return None;
    }
    let mut vals: Vec<u8> = Vec::new();
    let mut padding = 0;
    for &c in &cleaned {
        if c == b'=' {
            padding += 1;
            continue;
        }
        if padding > 0 {
            return None;
        }
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        vals.push(v);
    }
    if padding > 2 || (padding > 0 && cleaned.len() % 4 != 0) {
        return None;
    }
    let mut out = Vec::new();
    for chunk in vals.chunks(4) {
        let mut n: u32 = 0;
        for i in 0..4 {
            n = (n << 6) | *chunk.get(i).unwrap_or(&0) as u32;
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// Install `atob` / `btoa` on the global (window + worker).
pub(crate) fn install_atob_btoa(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let atob = native_fn(ctx, "atob", 1, state, |_this, args, _state, ctx| {
        let input = arg_string(args, 0, ctx)?;
        match b64_decode(&input) {
            // Binary string: one code point per byte.
            Some(bytes) => Ok(js_str(
                &bytes.iter().map(|b| *b as char).collect::<String>(),
            )),
            None => Err(throw_dom_exception(
                ctx,
                "InvalidCharacterError",
                "Failed to execute 'atob' on 'Window': The string to be decoded is not correctly encoded.",
            )),
        }
    });
    ctx.global_object()
        .set(js_string!("atob"), atob, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    let btoa = native_fn(ctx, "btoa", 1, state, |_this, args, _state, ctx| {
        let input = arg_string(args, 0, ctx)?;
        let mut bytes = Vec::new();
        for c in input.chars() {
            if (c as u32) > 0xff {
                return Err(throw_dom_exception(
                    ctx,
                    "InvalidCharacterError",
                    "Failed to execute 'btoa' on 'Window': The string to be encoded contains characters outside of the Latin1 range.",
                ));
            }
            bytes.push(c as u8);
        }
        Ok(js_str(&b64_encode(&bytes)))
    });
    ctx.global_object()
        .set(js_string!("btoa"), btoa, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    let _ = js_bool(true);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b64_roundtrip_and_forgiving() {
        assert_eq!(b64_encode(b"hello veyra"), "aGVsbG8gdmV5cmE=");
        assert_eq!(b64_decode("aGVsbG8gdmV5cmE=").unwrap(), b"hello veyra");
        assert_eq!(b64_decode(" aGVs\nbG8= ").unwrap(), b"hello");
        assert_eq!(b64_decode("YQ").unwrap(), b"a");
        assert!(b64_decode("Y").is_none());
        assert!(b64_decode("!!==").is_none());
        assert!(b64_decode("YQ==YQ==").is_none());
    }
}
