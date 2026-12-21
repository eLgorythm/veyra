//! `URLSearchParams` (M83) — `application/x-www-form-urlencoded`
//! parsing / serialization + the live `URL.searchParams` binding.
//!
//! Design (plan §0.3, §2.1): a params object holds ordered pairs
//! in a shared `Rc<RefCell<Vec<(String, String)>>>`. A standalone
//! `new URLSearchParams(...)` owns its pairs; the object returned
//! by `url.searchParams` ALSO holds a shared link to the owning
//! URL's `Rc<RefCell<VeyraUrl>>` (`live_url`). Every read re-syncs
//! the pairs from `url.query` first and every mutation writes the
//! serialized query back into it, so `params.set(...)` changes
//! `url.href` and `url.search = "..."` changes the params —
//! both directions, one source of truth (the URL's query string).
//! The params object is cached per URL under
//! `__urlsearchparams_<id>` in `__veyra_refs` (the XHR
//! `__xhr_<id>` pattern), so `url.searchParams ===
//! url.searchParams` holds.
//!
//! Iteration (`keys` / `values` / `entries` / `for...of`) is a
//! native iterator object holding the shared pairs `Rc` + an
//! index — mutations during iteration are visible, like the
//! spec's live view.
//!
//! Percent-decoding is strict about malformed input: a `%` not
//! followed by two hex digits is kept literally (spec). The
//! serializer emits uppercase `%XX` and `+` for space (spec).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue,
};
use boa_engine::object::{
    builtins::{JsArray, JsFunction},
    FunctionObjectBuilder, ObjectInitializer,
};
use boa_engine::symbol::JsSymbol;
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};
use veyra_core::VeyraUrl;

use crate::bindings::{
    arg_string, define_accessor, get_from_refs, js_bool, js_str, native_fn, set_method,
    store_in_refs, type_error,
};
use crate::runtime::{boa_error_to_js, HostState, JsError};

/// Ordered query pairs — the single source of truth for one
/// params object (shared with its iterators).
pub(crate) type ParamPairs = Vec<(String, String)>;

/// Parse an `application/x-www-form-urlencoded` string into
/// pairs. A leading `?` is stripped by the caller (the ctor
/// does it; `URL.search` parsing does it too).
pub(crate) fn parse_query(input: &str) -> ParamPairs {
    let mut out = Vec::new();
    if input.is_empty() {
        return out;
    }
    for part in input.split('&') {
        if part.is_empty() {
            continue;
        }
        let (name, value) = match part.split_once('=') {
            Some((n, v)) => (n, v),
            None => (part, ""),
        };
        out.push((decode_component(name), decode_component(value)));
    }
    out
}

/// Serialize pairs as `application/x-www-form-urlencoded`
/// (space → `+`, `%XX` uppercase hex).
pub(crate) fn serialize_query(pairs: &[(String, String)]) -> String {
    let mut out = String::new();
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        out.push_str(&encode_component(k));
        out.push('=');
        out.push_str(&encode_component(v));
    }
    out
}

/// Percent-encode one component: alphanumerics + `*-._` pass
/// through, space becomes `+`, everything else is `%XX`
/// (uppercase hex).
fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Percent-decode one component: `+` → space; `%XX` → the byte
/// (bytes are collected and UTF-8-decoded lossily at the end);
/// a malformed `%` (not followed by two hex digits) is kept
/// literally.
fn decode_component(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len()
                && bytes[i + 1].is_ascii_hexdigit()
                && bytes[i + 2].is_ascii_hexdigit() =>
            {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("00");
                let v = u8::from_str_radix(hex, 16).unwrap_or(0);
                out.push(v);
                i += 3;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Mutable state of one `URLSearchParams` instance. Plain Rust
/// data only (pairs are plain strings; the URL link is a plain
/// `Rc`), so the empty `Trace` impl is sound.
#[derive(Debug)]
pub(crate) struct UrlSearchParamsData {
    pub pairs: Rc<RefCell<ParamPairs>>,
    /// Live link to the owning URL (only for the object returned
    /// by `url.searchParams`); `None` for a standalone params
    /// object built by the constructor.
    pub live_url: Option<Rc<RefCell<VeyraUrl>>>,
}

unsafe impl Trace for UrlSearchParamsData {
    custom_trace!(this, _mark, {});
}

impl Finalize for UrlSearchParamsData {}

impl JsData for UrlSearchParamsData {}

/// `this` must be a `URLSearchParams` wrapper.
fn this_params(this: &BoaValue) -> Result<Rc<UrlSearchParamsData>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error(
            "method called on a non-URLSearchParams object",
        ));
    };
    let Some(data) = obj.downcast_ref::<UrlSearchParamsData>() else {
        return Err(type_error(
            "method called on a non-URLSearchParams object",
        ));
    };
    // Rebuild the shared handle from the stored `Rc`s — the
    // native data IS the shared state (cloning the `Rc`s is
    // cheap and keeps the same pairs / live URL).
    Ok(Rc::new(UrlSearchParamsData {
        pairs: data.pairs.clone(),
        live_url: data.live_url.clone(),
    }))
}

/// Re-sync a live params object's pairs from its URL's query
/// (the URL is the source of truth — `url.search = "..."`
/// must be visible through the params object afterwards).
fn sync_from_url(data: &UrlSearchParamsData) {
    if let Some(url) = &data.live_url {
        let query = url.borrow().query.clone().unwrap_or_default();
        *data.pairs.borrow_mut() = parse_query(&query);
    }
}

/// Write a live params object's pairs back into its URL's query
/// (the params are the source of truth after a mutation).
fn sync_to_url(data: &UrlSearchParamsData) {
    if let Some(url) = &data.live_url {
        let serialized = serialize_query(&data.pairs.borrow());
        url.borrow_mut().query = if serialized.is_empty() {
            None
        } else {
            Some(serialized)
        };
    }
}

/// Build a `URLSearchParams` JS object around shared state.
/// Used by the constructor and by the `URL.searchParams` getter
/// (which passes the live URL link).
pub(crate) fn make_params_object(
    pairs: Rc<RefCell<ParamPairs>>,
    live_url: Option<Rc<RefCell<VeyraUrl>>>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__url_search_params_proto", ctx)
        .and_then(|v| v.as_object())
    {
        Some(proto) => proto,
        None => return Err(type_error("URLSearchParams prototype not installed")),
    };
    Ok(ObjectInitializer::with_native_data_and_proto(
        UrlSearchParamsData { pairs, live_url },
        proto,
        ctx,
    )
    .build())
}

/// The params object for one URL (the live `searchParams`
/// binding): cached per URL id in `__veyra_refs`, so repeated
/// access returns the same object. Called from `bindings.rs`
/// (`URL` proto getter) — lives here because the shape is this
/// module's.
pub(crate) fn params_for_url(
    url_id: u64,
    url: Rc<RefCell<VeyraUrl>>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let key = format!("__urlsearchparams_{url_id}");
    if let Some(existing) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        return Ok(existing);
    }
    let query = url.borrow().query.clone().unwrap_or_default();
    let pairs = Rc::new(RefCell::new(parse_query(&query)));
    let obj = make_params_object(pairs, Some(url), ctx, state)?;
    store_in_refs(state, &key, BoaValue::from(obj.clone()), ctx);
    Ok(obj)
}

/// Extract the pairs of a `URLSearchParams` value (for the
/// fetch/XHR body wiring): `Some` serialized form, `None` when
/// the value is not a params object.
pub(crate) fn params_of(value: &BoaValue) -> Option<String> {
    let obj = value.as_object()?;
    let data = obj.downcast_ref::<UrlSearchParamsData>()?;
    sync_from_url(&data);
    let borrowed = data.pairs.borrow();
    Some(serialize_query(&borrowed))
}

// ---------------------------------------------------------------------------
// Iteration
// ---------------------------------------------------------------------------

/// Native data of a params iterator: the shared pairs + a
/// cursor + which view it yields (0 keys, 1 values, 2 entries).
#[derive(Debug)]
struct ParamsIteratorData {
    pairs: Rc<RefCell<ParamPairs>>,
    index: Rc<Cell<usize>>,
    kind: u8,
}

unsafe impl Trace for ParamsIteratorData {
    custom_trace!(this, _mark, {});
}

impl Finalize for ParamsIteratorData {}

impl JsData for ParamsIteratorData {}

/// Build one iterator object (`keys` / `values` / `entries`).
fn make_params_iterator(
    data: &UrlSearchParamsData,
    kind: u8,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__params_iterator_proto", ctx)
        .and_then(|v| v.as_object())
    {
        Some(proto) => proto,
        None => return Err(type_error("URLSearchParams iterator prototype not installed")),
    };
    Ok(ObjectInitializer::with_native_data_and_proto(
        ParamsIteratorData {
            pairs: data.pairs.clone(),
            index: Rc::new(Cell::new(0)),
            kind,
        },
        proto,
        ctx,
    )
    .build())
}

/// The iterator prototype: a single `next()` method returning
/// `{ value, done }` plain objects.
fn build_params_iterator_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    set_method(&proto, ctx, state, "next", 0, |this, _args, _state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("next called on a non-iterator"));
        };
        let Some(data) = obj.downcast_ref::<ParamsIteratorData>() else {
            return Err(type_error("next called on a non-iterator"));
        };
        let pairs = data.pairs.borrow();
        let i = data.index.get();
        let result = ObjectInitializer::new(ctx).build();
        if i >= pairs.len() {
            let _ = result.set(js_string!("value"), BoaValue::undefined(), false, ctx);
            let _ = result.set(js_string!("done"), js_bool(true), false, ctx);
            return Ok(BoaValue::from(result));
        }
        let (k, v) = &pairs[i];
        data.index.set(i + 1);
        let value = match data.kind {
            0 => js_str(k),
            1 => js_str(v),
            _ => BoaValue::from(JsArray::from_iter([js_str(k), js_str(v)], ctx)),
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

fn build_params_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    set_method(&proto, ctx, state, "append", 2, |this, args, _state, ctx| {
        let data = this_params(this)?;
        let name = arg_string(args, 0, ctx)?;
        let value = arg_string(args, 1, ctx)?;
        sync_from_url(&data);
        data.pairs.borrow_mut().push((name, value));
        sync_to_url(&data);
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "delete", 1, |this, args, _state, ctx| {
        let data = this_params(this)?;
        let name = arg_string(args, 0, ctx)?;
        sync_from_url(&data);
        data.pairs.borrow_mut().retain(|(k, _)| k != &name);
        sync_to_url(&data);
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "get", 1, |this, args, _state, ctx| {
        let data = this_params(this)?;
        let name = arg_string(args, 0, ctx)?;
        sync_from_url(&data);
        for (k, v) in data.pairs.borrow().iter() {
            if k == &name {
                return Ok(js_str(v));
            }
        }
        Ok(BoaValue::null())
    });

    set_method(&proto, ctx, state, "getAll", 1, |this, args, _state, ctx| {
        let data = this_params(this)?;
        let name = arg_string(args, 0, ctx)?;
        sync_from_url(&data);
        let values: Vec<BoaValue> = data
            .pairs
            .borrow()
            .iter()
            .filter(|(k, _)| k == &name)
            .map(|(_, v)| js_str(v))
            .collect();
        Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
    });

    set_method(&proto, ctx, state, "has", 1, |this, args, _state, ctx| {
        let data = this_params(this)?;
        let name = arg_string(args, 0, ctx)?;
        sync_from_url(&data);
        let borrowed = data.pairs.borrow();
        let found = borrowed.iter().any(|(k, _)| k == &name);
        Ok(js_bool(found))
    });

    set_method(&proto, ctx, state, "set", 2, |this, args, _state, ctx| {
        let data = this_params(this)?;
        let name = arg_string(args, 0, ctx)?;
        let value = arg_string(args, 1, ctx)?;
        sync_from_url(&data);
        let mut pairs = data.pairs.borrow_mut();
        let mut found = false;
        pairs.retain(|(k, _)| {
            if k == &name {
                if found {
                    return false;
                }
                found = true;
            }
            true
        });
        if found {
            for (k, v) in pairs.iter_mut() {
                if k == &name {
                    *v = value;
                    break;
                }
            }
        } else {
            pairs.push((name, value));
        }
        drop(pairs);
        sync_to_url(&data);
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "sort", 0, |this, _args, _state, _ctx| {
        let data = this_params(this)?;
        sync_from_url(&data);
        // `sort_by` is stable in Rust — equal names keep their
        // relative order (spec).
        data.pairs
            .borrow_mut()
            .sort_by(|(a, _), (b, _)| a.cmp(b));
        sync_to_url(&data);
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "keys", 0, |this, _args, state, ctx| {
        let data = this_params(this)?;
        sync_from_url(&data);
        Ok(BoaValue::from(make_params_iterator(&data, 0, ctx, state)?))
    });

    set_method(&proto, ctx, state, "values", 0, |this, _args, state, ctx| {
        let data = this_params(this)?;
        sync_from_url(&data);
        Ok(BoaValue::from(make_params_iterator(&data, 1, ctx, state)?))
    });

    set_method(&proto, ctx, state, "entries", 0, |this, _args, state, ctx| {
        let data = this_params(this)?;
        sync_from_url(&data);
        Ok(BoaValue::from(make_params_iterator(&data, 2, ctx, state)?))
    });

    set_method(
        &proto,
        ctx,
        state,
        "forEach",
        1,
        |this, args, _state, ctx| {
            let data = this_params(this)?;
            let Some(callback) = args.first().and_then(|v| v.as_object()) else {
                return Err(type_error("URLSearchParams.forEach requires a callback"));
            };
            let Some(func) = JsFunction::from_object(callback) else {
                return Err(type_error("URLSearchParams.forEach requires a callback"));
            };
            let this_arg = args
                .get(1)
                .cloned()
                .unwrap_or(BoaValue::undefined());
            sync_from_url(&data);
            let pairs: ParamPairs = data.pairs.borrow().clone();
            let params_obj = BoaValue::from(
                this.as_object()
                    .unwrap_or_else(|| JsObject::with_object_proto(ctx.intrinsics())),
            );
            for (k, v) in &pairs {
                func.call(&this_arg, &[js_str(v), js_str(k), params_obj.clone()], ctx)?;
            }
            Ok(BoaValue::undefined())
        },
    );

    set_method(&proto, ctx, state, "toString", 0, |this, _args, _state, _ctx| {
        let data = this_params(this)?;
        sync_from_url(&data);
        let borrowed = data.pairs.borrow();
        Ok(js_str(&serialize_query(&borrowed)))
    });

    // `for...of` / spread: `Symbol.iterator` is `entries()`
    // (spec).
    let iterator_fn = native_fn(ctx, "[Symbol.iterator]", 0, state, |this, _args, state, ctx| {
        let data = this_params(this)?;
        sync_from_url(&data);
        Ok(BoaValue::from(make_params_iterator(&data, 2, ctx, state)?))
    });
    let _ = proto.set(
        JsSymbol::iterator(),
        BoaValue::from(iterator_fn),
        false,
        ctx,
    );

    let get = native_fn(ctx, "get size", 0, state, |this, _args, _state, _ctx| {
        let data = this_params(this)?;
        sync_from_url(&data);
        let len = data.pairs.borrow().len();
        Ok(BoaValue::from(len as f64))
    });
    define_accessor(&proto, "size", Some(get), None, ctx)?;

    Ok(proto)
}

/// Parse a constructor argument into pairs: string (leading
/// `?` stripped), sequence of pairs, record object, or another
/// `URLSearchParams` (copied).
fn pairs_from_init(init: &BoaValue, ctx: &mut Context) -> Result<ParamPairs, BoaError> {
    if init.is_string() {
        let s = init.to_string(ctx)?.to_std_string_lossy();
        let s = s.strip_prefix('?').unwrap_or(&s);
        return Ok(parse_query(s));
    }
    let Some(obj) = init.as_object() else {
        // Numbers / booleans stringify (WebIDL `USVString`
        // conversion of a scalar init).
        return Ok(parse_query(
            &init.to_string(ctx)?.to_std_string_lossy(),
        ));
    };
    // Another URLSearchParams: copy its (synced) pairs.
    if let Some(data) = obj.downcast_ref::<UrlSearchParamsData>() {
        sync_from_url(&data);
        return Ok(data.pairs.borrow().clone());
    }
    // A sequence of pairs: an array whose elements are arrays
    // of exactly two items.
    if obj.is_array() {
        let len = obj
            .get(js_string!("length"), ctx)?
            .as_number()
            .unwrap_or(0.0)
            .max(0.0) as usize;
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            let item = obj.get(JsString::from(i.to_string()), ctx)?;
            let Some(item_obj) = item.as_object() else {
                return Err(type_error(
                    "URLSearchParams sequence element is not a pair",
                ));
            };
            if !item_obj.is_array() {
                return Err(type_error(
                    "URLSearchParams sequence element is not a pair",
                ));
            }
            let k = item_obj
                .get(js_string!("0"), ctx)?
                .to_string(ctx)?
                .to_std_string_lossy();
            let v = item_obj
                .get(js_string!("1"), ctx)?
                .to_string(ctx)?
                .to_std_string_lossy();
            out.push((k, v));
        }
        return Ok(out);
    }
    // A record: own string keys, values stringified.
    let mut out = Vec::new();
    for key in obj.own_property_keys(ctx)? {
        let boa_engine::property::PropertyKey::String(name) = key else {
            continue;
        };
        let value = obj.get(name.clone(), ctx)?;
        out.push((
            name.to_std_string_lossy(),
            value.to_string(ctx)?.to_std_string_lossy(),
        ));
    }
    Ok(out)
}

fn build_params_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let proto = build_params_proto(ctx, state)?;
    store_in_refs(
        state,
        "__url_search_params_proto",
        BoaValue::from(proto.clone()),
        ctx,
    );
    let iter_proto = build_params_iterator_proto(ctx, state)?;
    store_in_refs(
        state,
        "__params_iterator_proto",
        BoaValue::from(iter_proto),
        ctx,
    );

    let native = crate::bindings::make_native(state, |_this, args, state, ctx| {
        let pairs = match args.first() {
            None => Vec::new(),
            Some(v) if v.is_undefined() || v.is_null() => Vec::new(),
            Some(v) => pairs_from_init(v, ctx)?,
        };
        let obj = make_params_object(Rc::new(RefCell::new(pairs)), None, ctx, state)?;
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("URLSearchParams")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
    }
    let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    Ok(ctor)
}

/// Install the `URLSearchParams` global (called from
/// `install_globals`).
pub(crate) fn install_url_search_params(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let ctor = build_params_constructor(ctx, state)?;
    ctx.global_object()
        .set(js_string!("URLSearchParams"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pure-Rust tests (M83 follow-up): `parse_query` takes
    /// only `&str` — no Boa runtime is started here, so these
    /// run in the stub battery too and prove the helper is
    /// directly testable / reusable by Rust-side subsystems.
    #[test]
    fn parse_query_basics() {
        assert_eq!(
            parse_query("a=1&b=2"),
            vec![
                ("a".to_string(), "1".to_string()),
                ("b".to_string(), "2".to_string()),
            ]
        );
        assert!(parse_query("").is_empty());
        // No `=` means an empty value; empty parts are skipped.
        assert_eq!(
            parse_query("flag&&x="),
            vec![
                ("flag".to_string(), "".to_string()),
                ("x".to_string(), "".to_string()),
            ]
        );
    }

    #[test]
    fn parse_query_decoding() {
        // `+` is a space, `%XX` decodes (upper- and lowercase
        // hex), a malformed `%` stays literal.
        assert_eq!(
            parse_query("q=hello+world&u=%2Fhome%2f&bad=%zz&half=%2"),
            vec![
                ("q".to_string(), "hello world".to_string()),
                ("u".to_string(), "/home/".to_string()),
                ("bad".to_string(), "%zz".to_string()),
                ("half".to_string(), "%2".to_string()),
            ]
        );
    }

    #[test]
    fn parse_query_round_trip() {
        let pairs = parse_query("a=1&b=hello+world");
        assert_eq!(serialize_query(&pairs), "a=1&b=hello+world");
    }
}
