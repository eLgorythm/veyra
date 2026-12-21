//! `Headers` (M166) — Fetch §5.1 Headers class: `new Headers(init?)`,
//! `set` / `append` / `delete` / `get` / `has` / `getSetCookie` /
//! `keys` / `values` / `entries` / `forEach` / `@@iterator`.
//!
//! The module is UNGATED (not behind the `js` feature) so the pure
//! header-list core + its unit tests run in the stub battery too
//! (M166 §5 pins stub +9); only the Boa surface (the `HeadersData`
//! wrapper, prototype, constructor, iterators, install) is behind
//! `#[cfg(feature = "js")]`, the `inner_text` / `indexed_db`
//! precedent.
//!
//! Storage: names are stored LOWERCASED, the list kept SORTED by
//! name (stable for equal names, so insertion order among equal
//! names is preserved) via binary-search insert. That is observably
//! equivalent to the spec's casing-preserving list: `get` / `has`
//! are case-insensitive and sort-and-combine lowercases for
//! iteration anyway.
//!
//! Live-text pinning (Fetch Standard, read 2026-12-05,
//! https://fetch.spec.whatwg.org/ — the two load-bearing rules,
//! quoted verbatim in `docs/HEADERS_EVALUATION.md` §4):
//!
//! - `get(name)` COMBINES all values with `", "` — including
//!   `set-cookie`. The live "get a header" algorithm (§2.2) has NO
//!   set-cookie exception; the plan's §0.1.1 premise that it does
//!   was wrong and the live text wins (plan §4).
//! - The set-cookie exception lives ONLY in "sort and combine"
//!   (§2.2): iteration yields one entry per `set-cookie` value,
//!   never combined. `getSetCookie()` returns the raw
//!   `set-cookie` values, one per entry, never combined.
//! - `append` / `set` normalize the value first (strip leading /
//!   trailing HTTP whitespace: TAB / LF / CR / SP) and then
//!   validate: invalid name (not a token) or invalid value
//!   (NUL / CR / LF) throws `TypeError`; guard `"immutable"`
//!   throws `TypeError` naming the guard.
//! - Constructor init: absent / `undefined` → empty; a Headers
//!   instance → copy via its iteration view (WebIDL converts the
//!   iterable as a sequence of its sorted+combined pairs — so a
//!   copy keeps one `"1, 2"` entry where the source had two, and
//!   keeps `set-cookie` values separate); a sequence of pairs →
//!   append each (a pair whose size is not 2 throws `TypeError`);
//!   a record → append each own string-keyed entry; anything else
//!   (including `null`, a non-object scalar) throws `TypeError`
//!   (the union has no string member).
//! - Iteration snapshots the sort-and-combine view at creation
//!   (WebIDL: "the value pairs to iterate over are the return
//!   value of running sort and combine" — computed when the
//!   iterator is created).
//!
//! `is_valid_token` (RFC 7230 token) moved here from
//! `xhr_bindings.rs` (D1 in the eval): it is the SINGLE canonical
//! implementation — `xhr_bindings` / `ws_bindings` import it from
//! this module now. The move is required because the header core
//! is ungated while `xhr_bindings` is js-gated; no XHR behavior
//! changes.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

// ---------------------------------------------------------------------------
// Pure header-list core (no Boa — runs in every build, incl. stub)
// ---------------------------------------------------------------------------

/// RFC 7230 token: `!#$%&'*+-.^_`|~` + alphanumerics. Empty is not
/// a token. (Moved verbatim from `xhr_bindings.rs:186` — the single
/// canonical copy; `xhr_bindings` and `ws_bindings` import it here.)
pub(crate) fn is_valid_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.' | b'^'
                        | b'_' | b'`' | b'|' | b'~'
                )
        })
}

/// The Fetch §5.1 headers guard. M170 constructs all arms:
/// `None` from `new Headers()`, `Immutable` from fetch
/// responses + `Response.error()` / `Response.redirect()`,
/// `Request` / `RequestNoCors` from `new Request()` (the
/// no-cors arm when the mode is `no-cors`), `Response`
/// from `new Response()` / `Response.json()`.
///
/// (`dead_code` allowed: the `Request` / `RequestNoCors` /
/// `Response` arms are constructed by `request_bindings`
/// and the `Response` constructor in `bindings`.)
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeadersGuard {
    /// `new Headers()` — mutations apply.
    None,
    /// `response.headers` (fetch responses) — every mutation
    /// throws `TypeError` naming the guard.
    Immutable,
    /// `Request` headers (item 14) — forbidden names silently dropped.
    Request,
    /// `Request` with `no-cors` mode (item 14).
    RequestNoCors,
    /// `Response` constructed headers (item 14).
    Response,
}

/// Lowercase a header name for storage (plan §0.1: names are
/// stored lowercased).
pub(crate) fn normalize_header_name(name: &str) -> String {
    name.to_ascii_lowercase()
}

/// Fetch §2.2 "normalize a value": remove leading and trailing
/// HTTP whitespace bytes (TAB / LF / CR / SP — NOT form feed).
/// `str::trim` would also strip U+000C and Unicode whitespace,
/// which the spec does not.
pub(crate) fn normalize_header_value(value: &str) -> String {
    value
        .trim_matches(|c: char| matches!(c, '\t' | '\n' | '\r' | ' '))
        .to_string()
}

/// Fetch §2.2 "header value": no leading/trailing HTTP tab-or-space
/// and no NUL or HTTP newline bytes. Callers pass the NORMALIZED
/// value (spec order: normalize, then validate), so the
/// leading/trailing part is already gone and only the NUL / CR /
/// LF check remains — spelled out here so the invariant is visible.
pub(crate) fn is_valid_header_value(value: &str) -> bool {
    !value.bytes().any(|b| b == 0x00 || b == 0x0A || b == 0x0D)
}

/// Outcome of the Fetch §5.1 "validate a header" step when it
/// does NOT throw: apply the mutation, or silently skip it (the
/// `request` / `response` / `request-no-cors` guard arms —
/// constructed by the js-gated `guard_outcome` in M170, which
/// is the only caller that can see the `cors` predicates).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MutationCheck {
    Allow,
    SilentSkip,
}

/// Fetch §5.1 "validate a header (name, value) for a Headers
/// object": invalid name/value → `Err` (the `TypeError` message);
/// guard `"immutable"` → `Err` naming the guard; otherwise
/// `Allow`. The guard-specific SILENT-SKIP half of validate
/// (request + forbidden pair, response + `Set-Cookie`,
/// request-no-cors + non-safelisted pair) lives in the
/// js-gated `guard_outcome` below: it needs the `cors`
/// predicates, which are js-gated while this core is not, so
/// `check_mutation` stays the pure name/value/immutable
/// validator and the guard step wraps it. (M166 left this
/// wiring to item 14; M170 is item 14.)
pub(crate) fn check_mutation(
    name: &str,
    value: &str,
    guard: HeadersGuard,
) -> Result<MutationCheck, String> {
    if !is_valid_token(name) {
        return Err(format!("Headers: invalid header name '{name}'"));
    }
    if !is_valid_header_value(value) {
        return Err(format!("Headers: invalid header value for '{name}'"));
    }
    match guard {
        HeadersGuard::Immutable => Err(
            "Cannot mutate Headers with immutable guard (response headers are read-only)"
                .to_string(),
        ),
        HeadersGuard::None
        | HeadersGuard::Request
        | HeadersGuard::RequestNoCors
        | HeadersGuard::Response => Ok(MutationCheck::Allow),
    }
}

/// Insert one pair keeping the list sorted by (lowercased) name,
/// stable: a new entry for an existing name goes AFTER the
/// existing ones, so equal names keep insertion order.
fn insert_sorted(list: &mut Vec<(String, String)>, name: String, value: String) {
    let pos = list.partition_point(|(k, _)| k.as_str() <= name.as_str());
    list.insert(pos, (name, value));
}

/// Fetch §5.1 `append(name, value)`: normalize the value,
/// validate (name, value, guard), then append to the list.
/// `Err` is the `TypeError` message; `Ok` covers both applied
/// and silently-skipped (guard) outcomes.
pub(crate) fn append_to_list(
    list: &mut Vec<(String, String)>,
    name: &str,
    value: &str,
    guard: HeadersGuard,
) -> Result<(), String> {
    let value = normalize_header_value(value);
    match check_mutation(name, &value, guard)? {
        MutationCheck::Allow => {
            insert_sorted(list, normalize_header_name(name), value);
        }
        MutationCheck::SilentSkip => {}
    }
    Ok(())
}

/// Fetch §5.1 `set(name, value)`: normalize, validate, then "set
/// in the list" — the first entry with the name takes the new
/// value and the others are removed (implemented as remove-all +
/// one sorted insert; observably identical, and it keeps the
/// sorted invariant).
pub(crate) fn set_in_list(
    list: &mut Vec<(String, String)>,
    name: &str,
    value: &str,
    guard: HeadersGuard,
) -> Result<(), String> {
    let value = normalize_header_value(value);
    match check_mutation(name, &value, guard)? {
        MutationCheck::Allow => {
            let lower = normalize_header_name(name);
            list.retain(|(k, _)| k != &lower);
            insert_sorted(list, lower, value);
        }
        MutationCheck::SilentSkip => {}
    }
    Ok(())
}

/// Fetch §5.1 `delete(name)`: the method steps validate
/// `(name, "")` — an empty value is always valid, so only the
/// name and the guard matter — then remove ALL entries with the
/// name. Deleting an absent name is a silent no-op.
pub(crate) fn delete_from_list(
    list: &mut Vec<(String, String)>,
    name: &str,
    guard: HeadersGuard,
) -> Result<(), String> {
    match check_mutation(name, "", guard)? {
        MutationCheck::Allow => {
            let lower = normalize_header_name(name);
            list.retain(|(k, _)| k != &lower);
        }
        MutationCheck::SilentSkip => {}
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Guard-aware mutations (M170, js-gated): the pure
// `append_to_list` / `set_in_list` / `delete_from_list`
// above validate name/value + the immutable guard only.
// The `Request` / `RequestNoCors` / `Response` guard
// semantics need the `cors` predicates, which are
// js-gated (`#[cfg(feature = "js")] mod cors`), so the
// guard step lives here, not in the ungated core —
// `check_mutation` stays the pure validator and these
// functions are the spec's `append` / `set` / `delete`
// method steps (Fetch §5.1, live text read 2026-12-06).
// ---------------------------------------------------------------------------

/// Which method step is being validated (the no-CORS
/// rule differs: `append` checks the COMBINED value,
/// `set` the new value, `delete` only the NAME).
#[cfg(feature = "js")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GuardOp {
    Append,
    Set,
    Delete,
}

/// Fetch §2.2.2 "forbidden response-header name":
/// byte-case-insensitive `Set-Cookie`, `Set-Cookie2`.
/// (Name-only — no `cors` dependency, so this one could
/// live in the core; it sits here next to the other
/// guard predicates so the whole guard step is in one
/// place.)
#[cfg(feature = "js")]
fn is_forbidden_response_header_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("set-cookie") || name.eq_ignore_ascii_case("set-cookie2")
}

/// The guard step of Fetch §5.1 validate + the
/// `request-no-cors` append/set/delete rules: `SilentSkip`
/// when the mutation must be silently dropped, `Allow`
/// when it applies. `Err` (from `check_mutation`) is the
/// name/value/immutable `TypeError`. `list` is the CURRENT
/// list (the no-CORS append rule needs the combined
/// value); `value` must already be normalized (the spec
/// normalizes before validating).
#[cfg(feature = "js")]
fn guard_outcome(
    guard: HeadersGuard,
    list: &[(String, String)],
    name: &str,
    value: &str,
    op: GuardOp,
) -> Result<MutationCheck, String> {
    // Name/value/immutable first (the pure validator).
    check_mutation(name, value, guard)?;
    let skip = match guard {
        HeadersGuard::None | HeadersGuard::Immutable => false,
        HeadersGuard::Request => match op {
            // `delete` validates `(name, "")` (spec note:
            // the dummy empty value "ought not to have any
            // negative repercussions").
            GuardOp::Delete => crate::cors::is_forbidden_request_header(name, ""),
            _ => crate::cors::is_forbidden_request_header(name, value),
        },
        HeadersGuard::Response => is_forbidden_response_header_name(name),
        HeadersGuard::RequestNoCors => match op {
            GuardOp::Append => {
                let combined = match get_from_list(list, name) {
                    Some(existing) => format!("{existing}, {value}"),
                    None => value.to_string(),
                };
                !crate::cors::is_no_cors_safelisted_header(name, &combined)
            }
            GuardOp::Set => !crate::cors::is_no_cors_safelisted_header(name, value),
            // `delete` step 2: the NAME must be a
            // no-CORS-safelisted name or a privileged one
            // (`Range` is the only privileged name).
            GuardOp::Delete => {
                !crate::cors::is_no_cors_safelisted_header_name(name)
                    && !name.eq_ignore_ascii_case("range")
            }
        },
    };
    Ok(if skip {
        MutationCheck::SilentSkip
    } else {
        MutationCheck::Allow
    })
}

/// Fetch §5.1 "remove privileged no-CORS
/// request-headers": the only privileged name is `Range`
/// (live text L1148–1152).
#[cfg(feature = "js")]
fn remove_privileged_no_cors(list: &mut Vec<(String, String)>) {
    list.retain(|(k, _)| k != "range");
}

/// Fetch §5.1 `append` method steps (M170): normalize,
/// validate (+ guard skip), the no-CORS combined-value
/// rule, append, then remove privileged no-CORS headers
/// when the guard is `request-no-cors`.
#[cfg(feature = "js")]
pub(crate) fn headers_append(
    list: &mut Vec<(String, String)>,
    name: &str,
    value: &str,
    guard: HeadersGuard,
) -> Result<(), String> {
    let value = normalize_header_value(value);
    match guard_outcome(guard, list, name, &value, GuardOp::Append)? {
        MutationCheck::Allow => {
            insert_sorted(list, normalize_header_name(name), value);
            if guard == HeadersGuard::RequestNoCors {
                remove_privileged_no_cors(list);
            }
        }
        MutationCheck::SilentSkip => {}
    }
    Ok(())
}

/// Fetch §5.1 `set` method steps (M170): normalize,
/// validate (+ guard skip), the no-CORS pair rule, set
/// in the list, then remove privileged no-CORS headers
/// when the guard is `request-no-cors`.
#[cfg(feature = "js")]
pub(crate) fn headers_set(
    list: &mut Vec<(String, String)>,
    name: &str,
    value: &str,
    guard: HeadersGuard,
) -> Result<(), String> {
    let value = normalize_header_value(value);
    match guard_outcome(guard, list, name, &value, GuardOp::Set)? {
        MutationCheck::Allow => {
            let lower = normalize_header_name(name);
            list.retain(|(k, _)| k != &lower);
            insert_sorted(list, lower, value);
            if guard == HeadersGuard::RequestNoCors {
                remove_privileged_no_cors(list);
            }
        }
        MutationCheck::SilentSkip => {}
    }
    Ok(())
}

/// Fetch §5.1 `delete` method steps (M170): validate
/// `(name, "")` (+ guard skip), the no-CORS name rule,
/// delete when present, then remove privileged no-CORS
/// headers when the guard is `request-no-cors`.
#[cfg(feature = "js")]
pub(crate) fn headers_delete(
    list: &mut Vec<(String, String)>,
    name: &str,
    guard: HeadersGuard,
) -> Result<(), String> {
    match guard_outcome(guard, list, name, "", GuardOp::Delete)? {
        MutationCheck::Allow => {
            let lower = normalize_header_name(name);
            if has_in_list(list, name) {
                list.retain(|(k, _)| k != &lower);
                if guard == HeadersGuard::RequestNoCors {
                    remove_privileged_no_cors(list);
                }
            }
        }
        MutationCheck::SilentSkip => {}
    }
    Ok(())
}

/// Fill a header list from raw pairs through the guard
/// (M170): the Request/Response constructor fill — each
/// pair goes through the `append` method steps, so a
/// forbidden pair is skipped silently and a bad name
/// still throws `TypeError`.
#[cfg(feature = "js")]
pub(crate) fn fill_guarded(
    list: &mut Vec<(String, String)>,
    pairs: Vec<(String, String)>,
    guard: HeadersGuard,
) -> Result<(), String> {
    for (k, v) in pairs {
        headers_append(list, &k, &v, guard)?;
    }
    Ok(())
}

/// Fetch §2.2 "get a header name from a header list": the values
/// of all headers whose name matches (case-insensitive), joined
/// with `", "`, in order — `None` when absent. NOTE: this
/// COMBINES `set-cookie` too — the live text has no set-cookie
/// exception in `get`; the exception is iteration-only (§4 of
/// the eval).
pub(crate) fn get_from_list(list: &[(String, String)], name: &str) -> Option<String> {
    let lower = normalize_header_name(name);
    let mut combined = String::new();
    let mut found = false;
    for (k, v) in list {
        if k == &lower {
            if found {
                combined.push_str(", ");
            }
            combined.push_str(v);
            found = true;
        }
    }
    if found {
        Some(combined)
    } else {
        None
    }
}

/// Fetch §5.1 `has(name)`: whether the list contains the name
/// (case-insensitive).
pub(crate) fn has_in_list(list: &[(String, String)], name: &str) -> bool {
    let lower = normalize_header_name(name);
    list.iter().any(|(k, _)| k == &lower)
}

/// Fetch §5.1 `getSetCookie()`: the values of all headers whose
/// name is `set-cookie`, in order — one entry per value, never
/// combined.
pub(crate) fn get_set_cookie(list: &[(String, String)]) -> Vec<String> {
    list.iter()
        .filter(|(k, _)| k == "set-cookie")
        .map(|(_, v)| v.clone())
        .collect()
}

/// Fetch §2.2 "sort and combine a header list": names sorted
/// (lowercase), values combined with `", "` — EXCEPT `set-cookie`,
/// whose values stay one entry per value. The stored list is
/// already sorted; the copy is re-sorted (stable) so the function
/// is correct on any input order (e.g. the constructor's
/// Headers-copy path).
pub(crate) fn sort_and_combine(list: &[(String, String)]) -> Vec<(String, String)> {
    let mut sorted: Vec<(String, String)> = list.to_vec();
    sorted.sort_by(|(a, _), (b, _)| a.cmp(b));
    let mut out: Vec<(String, String)> = Vec::with_capacity(sorted.len());
    let mut i = 0;
    while i < sorted.len() {
        let name = sorted[i].0.clone();
        let mut j = i;
        if name == "set-cookie" {
            while j < sorted.len() && sorted[j].0 == name {
                out.push((name.clone(), sorted[j].1.clone()));
                j += 1;
            }
        } else {
            let mut combined = String::new();
            while j < sorted.len() && sorted[j].0 == name {
                if !combined.is_empty() {
                    combined.push_str(", ");
                }
                combined.push_str(&sorted[j].1);
                j += 1;
            }
            out.push((name, combined));
        }
        i = j;
    }
    out
}

// ---------------------------------------------------------------------------
// Boa surface (js-gated): wrapper, prototype, constructor, iterators
// ---------------------------------------------------------------------------

#[cfg(feature = "js")]
use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue,
};
#[cfg(feature = "js")]
use boa_engine::object::{
    builtins::{JsArray, JsFunction},
    FunctionObjectBuilder, ObjectInitializer, Ref, RefMut,
};
#[cfg(feature = "js")]
use boa_engine::property::{PropertyDescriptor, PropertyKey};
#[cfg(feature = "js")]
use boa_engine::symbol::JsSymbol;
#[cfg(feature = "js")]
use boa_engine::JsData;
#[cfg(feature = "js")]
use boa_gc::{custom_trace, Finalize, Trace};
#[cfg(feature = "js")]
use crate::bindings::{
    arg_string, get_from_refs, js_bool, js_str, make_native, native_fn, set_method,
    store_in_refs, type_error,
};
#[cfg(feature = "js")]
use crate::runtime::{boa_error_to_js, HostState, JsError};

/// JS projection of a header list (M8 shape, M166 guard).
/// Holds only plain Rust data, so the empty `Trace` impl is sound.
#[cfg(feature = "js")]
#[derive(Debug)]
pub(crate) struct HeadersData {
    pub headers: Vec<(String, String)>,
    pub guard: HeadersGuard,
}

#[cfg(feature = "js")]
unsafe impl Trace for HeadersData {
    custom_trace!(this, _mark, {});
}

#[cfg(feature = "js")]
impl Finalize for HeadersData {}

#[cfg(feature = "js")]
impl JsData for HeadersData {}

/// `obj` must be a `Headers` wrapper (readers). Takes the
/// `JsObject` (not the `BoaValue`): `BoaValue::as_object()`
/// returns an OWNED handle, so a `Ref` borrowed from it cannot
/// escape the caller's scope — call sites bind the object first.
#[cfg(feature = "js")]
fn headers_ref<'a>(obj: &'a JsObject) -> Result<Ref<'a, HeadersData>, BoaError> {
    let Some(data) = obj.downcast_ref::<HeadersData>() else {
        return Err(type_error("method called on a non-Headers object"));
    };
    Ok(data)
}

/// `obj` must be a `Headers` wrapper (the three mutators).
/// Same owned-handle note as `headers_ref`.
#[cfg(feature = "js")]
fn headers_mut<'a>(obj: &'a JsObject) -> Result<RefMut<'a, HeadersData>, BoaError> {
    let Some(data) = obj.downcast_mut::<HeadersData>() else {
        return Err(type_error("method called on a non-Headers object"));
    };
    Ok(data)
}

/// Build a `Headers` object from raw header pairs. Wire /
/// response lists arrive in wire order with original casing —
/// normalized into the stored form (lowercase names, sorted,
/// stable for equal names). Values are trusted here: the wire
/// cannot carry CR / LF / NUL, and the constructor path validates
/// through `append_to_list` instead.
#[cfg(feature = "js")]
pub(crate) fn make_headers_object(
    headers: Vec<(String, String)>,
    guard: HeadersGuard,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__headers_proto", ctx).and_then(|v| v.as_object()) {
        Some(proto) => proto,
        None => return Err(type_error("Headers prototype not installed")),
    };
    let mut stored: Vec<(String, String)> = Vec::with_capacity(headers.len());
    for (k, v) in headers {
        insert_sorted(&mut stored, normalize_header_name(&k), v);
    }
    Ok(ObjectInitializer::with_native_data_and_proto(
        HeadersData {
            headers: stored,
            guard,
        },
        proto,
        ctx,
    )
    .build())
}

/// The `Headers` prototype: `get` / `has` / `set` / `append` /
/// `delete` / `getSetCookie` / `keys` / `values` / `entries` /
/// `forEach` / `@@iterator`, plus `Symbol.toStringTag`. Stored in
/// `__veyra_refs` as `__headers_proto`.
#[cfg(feature = "js")]
pub(crate) fn build_headers_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    set_method(&proto, ctx, state, "get", 1, |this, args, _state, ctx| {
        let name = arg_string(args, 0, ctx)?;
        if !is_valid_token(&name) {
            return Err(type_error("Headers.get: invalid header name"));
        }
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-Headers object"));
        };
        let data = headers_ref(&obj)?;
        match get_from_list(&data.headers, &name) {
            Some(v) => Ok(js_str(&v)),
            None => Ok(BoaValue::null()),
        }
    });
    set_method(&proto, ctx, state, "has", 1, |this, args, _state, ctx| {
        let name = arg_string(args, 0, ctx)?;
        if !is_valid_token(&name) {
            return Err(type_error("Headers.has: invalid header name"));
        }
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-Headers object"));
        };
        let data = headers_ref(&obj)?;
        Ok(js_bool(has_in_list(&data.headers, &name)))
    });
    set_method(&proto, ctx, state, "set", 2, |this, args, _state, ctx| {
        let name = arg_string(args, 0, ctx)?;
        let value = arg_string(args, 1, ctx)?;
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-Headers object"));
        };
        let mut data = headers_mut(&obj)?;
        let guard = data.guard;
        // M170: the guarded `set` — the Request /
        // RequestNoCors / Response guard semantics live in
        // `headers_set` (the pure `set_in_list` validates
        // name/value + immutable only).
        headers_set(&mut data.headers, &name, &value, guard).map_err(type_error)?;
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "append", 2, |this, args, _state, ctx| {
        let name = arg_string(args, 0, ctx)?;
        let value = arg_string(args, 1, ctx)?;
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-Headers object"));
        };
        let mut data = headers_mut(&obj)?;
        let guard = data.guard;
        // M170: the guarded `append` (see `set` above).
        headers_append(&mut data.headers, &name, &value, guard).map_err(type_error)?;
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "delete", 1, |this, args, _state, ctx| {
        let name = arg_string(args, 0, ctx)?;
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-Headers object"));
        };
        let mut data = headers_mut(&obj)?;
        let guard = data.guard;
        // M170: the guarded `delete` (see `set` above).
        headers_delete(&mut data.headers, &name, guard).map_err(type_error)?;
        Ok(BoaValue::undefined())
    });
    set_method(
        &proto,
        ctx,
        state,
        "getSetCookie",
        0,
        |this, _args, _state, ctx| {
            let Some(obj) = this.as_object() else {
                return Err(type_error("method called on a non-Headers object"));
            };
            let data = headers_ref(&obj)?;
            let values: Vec<BoaValue> =
                get_set_cookie(&data.headers).iter().map(|v| js_str(v)).collect();
            Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
        },
    );
    set_method(&proto, ctx, state, "keys", 0, |this, _args, state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-Headers object"));
        };
        let data = headers_ref(&obj)?;
        let pairs = Rc::new(sort_and_combine(&data.headers));
        Ok(BoaValue::from(make_headers_iterator(pairs, 0, ctx, state)?))
    });
    set_method(&proto, ctx, state, "values", 0, |this, _args, state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-Headers object"));
        };
        let data = headers_ref(&obj)?;
        let pairs = Rc::new(sort_and_combine(&data.headers));
        Ok(BoaValue::from(make_headers_iterator(pairs, 1, ctx, state)?))
    });
    set_method(&proto, ctx, state, "entries", 0, |this, _args, state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-Headers object"));
        };
        let data = headers_ref(&obj)?;
        let pairs = Rc::new(sort_and_combine(&data.headers));
        Ok(BoaValue::from(make_headers_iterator(pairs, 2, ctx, state)?))
    });
    set_method(
        &proto,
        ctx,
        state,
        "forEach",
        1,
        |this, args, _state, ctx| {
            let Some(callback) = args.first().and_then(|v| v.as_object()) else {
                return Err(type_error("Headers.forEach requires a callback"));
            };
            let Some(func) = JsFunction::from_object(callback) else {
                return Err(type_error("Headers.forEach requires a callback"));
            };
            let this_arg = args.get(1).cloned().unwrap_or(BoaValue::undefined());
            // Snapshot first, THEN call user code: the callback
            // may mutate this Headers object, and the sort-and-
            // combine borrow must not be live across the call
            // (a re-entrant `set` would panic on the live Ref).
            let pairs = {
                let Some(obj) = this.as_object() else {
                    return Err(type_error("method called on a non-Headers object"));
                };
                let data = headers_ref(&obj)?;
                sort_and_combine(&data.headers)
            };
            let headers_obj = BoaValue::from(
                this.as_object()
                    .unwrap_or_else(|| JsObject::with_object_proto(ctx.intrinsics())),
            );
            for (k, v) in &pairs {
                func.call(&this_arg, &[js_str(v), js_str(k), headers_obj.clone()], ctx)?;
            }
            Ok(BoaValue::undefined())
        },
    );
    // `for...of` / spread: `Symbol.iterator` is `entries()`
    // (spec).
    let iterator_fn = native_fn(ctx, "[Symbol.iterator]", 0, state, |this, _args, state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-Headers object"));
        };
        let data = headers_ref(&obj)?;
        let pairs = Rc::new(sort_and_combine(&data.headers));
        Ok(BoaValue::from(make_headers_iterator(pairs, 2, ctx, state)?))
    });
    let _ = proto.set(
        JsSymbol::iterator(),
        BoaValue::from(iterator_fn),
        false,
        ctx,
    );
    // `Symbol.toStringTag` — `Object.prototype.toString.call(h)`
    // is `"[object Headers]"`. Data property, non-writable /
    // non-enumerable / configurable, like the other built-ins.
    let tag_desc = PropertyDescriptor::builder()
        .value(js_str("Headers"))
        .writable(false)
        .enumerable(false)
        .configurable(true)
        .build();
    let _ = proto.define_property_or_throw(JsSymbol::to_string_tag(), tag_desc, ctx);
    Ok(proto)
}

// ---------------------------------------------------------------------------
// Iteration (snapshot of the sort-and-combine view, USP pattern)
// ---------------------------------------------------------------------------

/// Native data of a Headers iterator: the snapshot pairs + a
/// cursor + which view it yields (0 keys, 1 values, 2 entries).
#[cfg(feature = "js")]
#[derive(Debug)]
struct HeadersIteratorData {
    pairs: Rc<Vec<(String, String)>>,
    index: Rc<Cell<usize>>,
    kind: u8,
}

#[cfg(feature = "js")]
unsafe impl Trace for HeadersIteratorData {
    custom_trace!(this, _mark, {});
}

#[cfg(feature = "js")]
impl Finalize for HeadersIteratorData {}

#[cfg(feature = "js")]
impl JsData for HeadersIteratorData {}

/// Build one iterator object (`keys` / `values` / `entries`).
#[cfg(feature = "js")]
fn make_headers_iterator(
    pairs: Rc<Vec<(String, String)>>,
    kind: u8,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__headers_iterator_proto", ctx)
        .and_then(|v| v.as_object())
    {
        Some(proto) => proto,
        None => {
            return Err(type_error(
                "Headers iterator prototype not installed",
            ))
        }
    };
    Ok(ObjectInitializer::with_native_data_and_proto(
        HeadersIteratorData {
            pairs,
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
#[cfg(feature = "js")]
fn build_headers_iterator_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    set_method(&proto, ctx, state, "next", 0, |this, _args, _state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("next called on a non-iterator"));
        };
        let Some(data) = obj.downcast_ref::<HeadersIteratorData>() else {
            return Err(type_error("next called on a non-iterator"));
        };
        let i = data.index.get();
        let result = ObjectInitializer::new(ctx).build();
        if i >= data.pairs.len() {
            let _ = result.set(js_string!("value"), BoaValue::undefined(), false, ctx);
            let _ = result.set(js_string!("done"), js_bool(true), false, ctx);
            return Ok(BoaValue::from(result));
        }
        let (k, v) = &data.pairs[i];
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
    // returns `this` (spec).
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
// Constructor
// ---------------------------------------------------------------------------

/// Extract the constructor init's raw (name, value) pairs. A
/// Headers instance is copied via its iteration view (WebIDL
/// converts the iterable as a sequence of its sorted+combined
/// pairs); an array is a sequence of exactly-2 pairs; any other
/// object is a record of own string-keyed entries; a non-object
/// (including `null`) is a `TypeError` — the `HeadersInit` union
/// has no string member. Validation / normalization happens in
/// the caller via `append_to_list`, so a bad pair throws there.
/// `pub(crate)` in M170: the Request/Response constructor
/// fills reuse this (the `HeadersInit` shape is shared).
#[cfg(feature = "js")]
pub(crate) fn pairs_from_init(init: &BoaValue, ctx: &mut Context) -> Result<Vec<(String, String)>, BoaError> {
    let Some(obj) = init.as_object() else {
        return Err(type_error(
            "Headers constructor argument must be an object, an array of pairs, or a Headers instance",
        ));
    };
    // Another Headers: copy its (sorted, combined) pairs.
    if let Some(data) = obj.downcast_ref::<HeadersData>() {
        return Ok(sort_and_combine(&data.headers));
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
                    "Headers sequence element is not a pair",
                ));
            };
            if !item_obj.is_array() {
                return Err(type_error(
                    "Headers sequence element is not a pair",
                ));
            }
            let pair_len = item_obj
                .get(js_string!("length"), ctx)?
                .as_number()
                .unwrap_or(0.0)
                .max(0.0) as usize;
            if pair_len != 2 {
                return Err(type_error(
                    "Headers sequence element must have exactly 2 items",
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
    // M200 A200-H38: any iterable of pairs (Set, generator,
    // Headers-like), not only Array. WebIDL sequence conversion.
    if let Ok(iter_fn) = obj.get(JsSymbol::iterator(), ctx) {
        if let Some(func) = iter_fn.as_object()
            .and_then(boa_engine::object::builtins::JsFunction::from_object)
        {
            let iterator = func.call(&BoaValue::from(obj.clone()), &[], ctx)?;
            let Some(iter_obj) = iterator.as_object() else {
                return Err(type_error("Headers iterator is not an object"));
            };
            let next_fn = iter_obj.get(js_string!("next"), ctx)?;
            let Some(next) = next_fn.as_object()
                .and_then(boa_engine::object::builtins::JsFunction::from_object)
            else {
                return Err(type_error("Headers iterator has no next()"));
            };
            let mut out = Vec::new();
            loop {
                let step = next.call(&BoaValue::from(iter_obj.clone()), &[], ctx)?;
                let Some(step_obj) = step.as_object() else {
                    return Err(type_error("Headers iterator step is not an object"));
                };
                if step_obj.get(js_string!("done"), ctx)?.to_boolean() {
                    break;
                }
                let item = step_obj.get(js_string!("value"), ctx)?;
                let pair = pair_from_value(&item, ctx)?;
                out.push(pair);
                if out.len() > 100_000 {
                    return Err(type_error("Headers sequence too large"));
                }
            }
            return Ok(out);
        }
    }
    // A record: own string keys, values stringified.
    let mut out = Vec::new();
    for key in obj.own_property_keys(ctx)? {
        let PropertyKey::String(name) = key else {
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


/// One Headers pair from an iterable element: array or any
/// iterable yielding exactly two items (M200).
#[cfg(feature = "js")]
fn pair_from_value(item: &BoaValue, ctx: &mut Context) -> Result<(String, String), BoaError> {
    let Some(obj) = item.as_object() else {
        return Err(type_error("Headers sequence element is not a pair"));
    };
    let mut items: Vec<String> = Vec::new();
    if obj.is_array() {
        let len = obj.get(js_string!("length"), ctx)?.as_number().unwrap_or(0.0).max(0.0) as usize;
        for i in 0..len {
            items.push(obj.get(JsString::from(i.to_string()), ctx)?
                .to_string(ctx)?.to_std_string_lossy());
        }
    } else if let Ok(iter_fn) = obj.get(JsSymbol::iterator(), ctx) {
        let Some(func) = iter_fn.as_object()
            .and_then(boa_engine::object::builtins::JsFunction::from_object)
        else {
            return Err(type_error("Headers sequence element is not a pair"));
        };
        let iterator = func.call(&BoaValue::from(obj.clone()), &[], ctx)?;
        let Some(iter_obj) = iterator.as_object() else {
            return Err(type_error("Headers pair iterator is not an object"));
        };
        let next_fn = iter_obj.get(js_string!("next"), ctx)?;
        let Some(next) = next_fn.as_object()
            .and_then(boa_engine::object::builtins::JsFunction::from_object)
        else {
            return Err(type_error("Headers pair iterator has no next()"));
        };
        loop {
            let step = next.call(&BoaValue::from(iter_obj.clone()), &[], ctx)?;
            let Some(step_obj) = step.as_object() else {
                return Err(type_error("Headers pair step is not an object"));
            };
            if step_obj.get(js_string!("done"), ctx)?.to_boolean() { break; }
            items.push(step_obj.get(js_string!("value"), ctx)?
                .to_string(ctx)?.to_std_string_lossy());
            if items.len() > 2 { break; }
        }
    } else {
        return Err(type_error("Headers sequence element is not a pair"));
    }
    if items.len() != 2 {
        return Err(type_error("Headers sequence element must have exactly 2 items"));
    }
    Ok((items.remove(0), items.remove(0)))
}

/// The `Headers` constructor: `new Headers(init?)`, guard
/// `"none"` (Fetch §5.1 constructor steps), `length` 0 (the init
/// arg is optional — WebIDL). Reads `__headers_proto` from
/// `__veyra_refs` (built by `install_globals`); builds the
/// iterator proto and stores it as `__headers_iterator_proto`.
/// Links `ctor.prototype` ↔ `proto.constructor` (the
/// `XMLSerializer` pattern) so `instanceof Headers` holds.
#[cfg(feature = "js")]
fn build_headers_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let proto = match get_from_refs(state, "__headers_proto", ctx).and_then(|v| v.as_object()) {
        Some(proto) => proto,
        None => {
            return Err(boa_error_to_js(
                &type_error("Headers prototype not installed"),
                None,
            ))
        }
    };
    let iter_proto = build_headers_iterator_proto(ctx, state)?;
    store_in_refs(
        state,
        "__headers_iterator_proto",
        BoaValue::from(iter_proto),
        ctx,
    );
    let native = make_native(state, |_this, args, state, ctx| {
        let mut list: Vec<(String, String)> = Vec::new();
        if let Some(init) = args.first() {
            if !init.is_undefined() {
                let pairs = pairs_from_init(init, ctx)?;
                for (k, v) in pairs {
                    append_to_list(&mut list, &k, &v, HeadersGuard::None)
                        .map_err(type_error)?;
                }
            }
        }
        let obj = make_headers_object(list, HeadersGuard::None, ctx, state)?;
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("Headers")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    Ok(ctor)
}

/// Install the `Headers` global (called from `install_globals`,
/// right after `URLSearchParams` — the fetch-companions order).
#[cfg(feature = "js")]
pub(crate) fn install_headers(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let ctor = build_headers_constructor(ctx, state)?;
    ctx.global_object()
        .set(js_string!("Headers"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Unit tests — pure-Rust core only (no Boa), so they run in the
// stub battery too (M166 §5: stub 66 → 75). The Boa surface
// (constructor init forms over real JS values, the guard on a
// live `response.headers`, the `fetch()` interop) is pinned by
// the gate (`puppeteer-headers-bidi.mjs` 14/14).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn list_of(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn headers_ctor_init_forms() {
        // Record form: names lowercase, storage sorted.
        let mut list = Vec::new();
        for (k, v) in [("X-Foo", "bar"), ("Content-Type", "text/html")] {
            append_to_list(&mut list, k, v, HeadersGuard::None).unwrap();
        }
        assert_eq!(get_from_list(&list, "x-foo"), Some("bar".to_string()));
        assert_eq!(get_from_list(&list, "X-FOO"), Some("bar".to_string()));
        assert_eq!(
            sort_and_combine(&list),
            list_of(&[("content-type", "text/html"), ("x-foo", "bar")])
        );
        // Sequence form: duplicate names combine on read.
        let mut seq = Vec::new();
        for (k, v) in [("X-A", "1"), ("X-A", "2")] {
            append_to_list(&mut seq, k, v, HeadersGuard::None).unwrap();
        }
        assert_eq!(get_from_list(&seq, "x-a"), Some("1, 2".to_string()));
        // Headers-instance form: copy via the iteration view —
        // the copy is independent, and a combined value stays
        // one entry.
        let copy = sort_and_combine(&seq);
        let mut copy_list = copy.clone();
        set_in_list(&mut copy_list, "x-a", "9", HeadersGuard::None).unwrap();
        assert_eq!(get_from_list(&seq, "x-a"), Some("1, 2".to_string()));
        assert_eq!(
            get_from_list(&copy_list, "x-a"),
            Some("9".to_string())
        );
        // Absent init → empty list.
        let empty: Vec<(String, String)> = Vec::new();
        assert_eq!(get_from_list(&empty, "x"), None);
        assert!(!has_in_list(&empty, "x"));
        assert!(sort_and_combine(&empty).is_empty());
    }

    #[test]
    fn headers_set_replaces_append_combines() {
        let mut list = Vec::new();
        append_to_list(&mut list, "x-a", "1", HeadersGuard::None).unwrap();
        append_to_list(&mut list, "x-a", "2", HeadersGuard::None).unwrap();
        assert_eq!(get_from_list(&list, "x-a"), Some("1, 2".to_string()));
        assert_eq!(list.iter().filter(|(k, _)| k == "x-a").count(), 2);
        set_in_list(&mut list, "x-a", "3", HeadersGuard::None).unwrap();
        assert_eq!(get_from_list(&list, "x-a"), Some("3".to_string()));
        assert_eq!(list.iter().filter(|(k, _)| k == "x-a").count(), 1);
        // `set` on an absent name inserts.
        set_in_list(&mut list, "x-b", "4", HeadersGuard::None).unwrap();
        assert_eq!(get_from_list(&list, "x-b"), Some("4".to_string()));
    }

    #[test]
    fn headers_delete_removes_all() {
        let mut list = Vec::new();
        append_to_list(&mut list, "x-a", "1", HeadersGuard::None).unwrap();
        append_to_list(&mut list, "x-a", "2", HeadersGuard::None).unwrap();
        append_to_list(&mut list, "x-b", "3", HeadersGuard::None).unwrap();
        delete_from_list(&mut list, "x-a", HeadersGuard::None).unwrap();
        assert_eq!(get_from_list(&list, "x-a"), None);
        assert!(!has_in_list(&list, "x-a"));
        assert_eq!(get_from_list(&list, "x-b"), Some("3".to_string()));
        assert!(!sort_and_combine(&list)
            .iter()
            .any(|(k, _)| k == "x-a"));
        // Deleting an absent name is a silent no-op.
        delete_from_list(&mut list, "x-nope", HeadersGuard::None).unwrap();
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn headers_invalid_name_throws() {
        let mut list = Vec::new();
        for bad in ["Bad Name", "", "a\"b", "a(b", "a/b", "a:b"] {
            let err = append_to_list(&mut list, bad, "v", HeadersGuard::None).unwrap_err();
            assert!(err.contains("invalid header name"), "{bad}: {err}");
        }
        assert!(list.is_empty());
        // Valid tokens pass (incl. the full RFC 7230 symbol set).
        for good in ["X-Foo", "x", "!", "a~b", "Content-Type", "x-1_2.3"] {
            append_to_list(&mut list, good, "v", HeadersGuard::None).unwrap();
        }
        // `set` / `delete` validate the name too.
        assert!(set_in_list(&mut list, "Bad Name", "v", HeadersGuard::None).is_err());
        assert!(delete_from_list(&mut list, "", HeadersGuard::None).is_err());
    }

    #[test]
    fn headers_invalid_value_throws() {
        let mut list = Vec::new();
        // Only INTERIOR CR / LF / NUL throw: a value that is
        // only leading/trailing HTTP whitespace normalizes to
        // empty, which is a valid value (see below).
        for bad in ["a\nb", "a\rb", "a\0b", "x\ny\nz"] {
            let err = append_to_list(&mut list, "x", bad, HeadersGuard::None).unwrap_err();
            assert!(err.contains("invalid header value"), "{bad:?}: {err}");
        }
        assert!(list.is_empty());
        // Leading/trailing HTTP whitespace is stripped, not an error.
        append_to_list(&mut list, "x", "  v\t\r\n ", HeadersGuard::None).unwrap();
        assert_eq!(get_from_list(&list, "x"), Some("v".to_string()));
        // Interior TAB is allowed (only NUL / CR / LF are banned).
        append_to_list(&mut list, "y", "a\tb", HeadersGuard::None).unwrap();
        assert_eq!(get_from_list(&list, "y"), Some("a\tb".to_string()));
        // A whitespace-only value normalizes to empty — valid.
        append_to_list(&mut list, "z", "   ", HeadersGuard::None).unwrap();
        assert_eq!(get_from_list(&list, "z"), Some(String::new()));
    }

    #[test]
    fn headers_immutable_guard_throws() {
        let mut list = Vec::new();
        for (name, value) in [("x-a", "1"), ("x-b", "2")] {
            append_to_list(&mut list, name, value, HeadersGuard::None).unwrap();
        }
        let g = HeadersGuard::Immutable;
        for (label, r) in [
            ("append", append_to_list(&mut list, "x-c", "3", g)),
            ("set", set_in_list(&mut list, "x-a", "9", g)),
            ("delete", delete_from_list(&mut list, "x-a", g)),
        ] {
            let err = r.unwrap_err();
            assert!(
                err.contains("immutable"),
                "{label}: expected the guard message, got {err}"
            );
        }
        // The list is untouched by the refused mutations.
        assert_eq!(get_from_list(&list, "x-a"), Some("1".to_string()));
        assert_eq!(get_from_list(&list, "x-c"), None);
        // Guard `None` allows the same calls.
        append_to_list(&mut list, "x-c", "3", HeadersGuard::None).unwrap();
        assert_eq!(get_from_list(&list, "x-c"), Some("3".to_string()));
    }

    #[test]
    fn headers_get_combines_set_cookie_rule() {
        // Live Fetch Standard §2.2: `get` combines ALL values
        // with ", " — INCLUDING `set-cookie` (no exception in
        // `get`); only sort-and-combine keeps `set-cookie`
        // separate.
        let mut list = Vec::new();
        append_to_list(&mut list, "Set-Cookie", "a=1", HeadersGuard::None).unwrap();
        append_to_list(&mut list, "set-cookie", "b=2", HeadersGuard::None).unwrap();
        assert_eq!(
            get_from_list(&list, "set-cookie"),
            Some("a=1, b=2".to_string())
        );
        assert_eq!(
            get_set_cookie(&list),
            vec!["a=1".to_string(), "b=2".to_string()]
        );
        assert_eq!(
            sort_and_combine(&list),
            list_of(&[("set-cookie", "a=1"), ("set-cookie", "b=2")])
        );
        // A non-cookie name combines in the iteration view.
        append_to_list(&mut list, "x-a", "1", HeadersGuard::None).unwrap();
        append_to_list(&mut list, "x-a", "2", HeadersGuard::None).unwrap();
        assert_eq!(
            sort_and_combine(&list),
            list_of(&[
                ("set-cookie", "a=1"),
                ("set-cookie", "b=2"),
                ("x-a", "1, 2"),
            ])
        );
    }

    #[test]
    fn headers_iteration_sorted() {
        let mut list = Vec::new();
        // Inserted out of order — the stored list stays sorted.
        for (k, v) in [
            ("z-last", "1"),
            ("a-first", "2"),
            ("m-mid", "3"),
            ("a-first", "4"),
            ("set-cookie", "s=1"),
            ("set-cookie", "s=2"),
        ] {
            append_to_list(&mut list, k, v, HeadersGuard::None).unwrap();
        }
        assert_eq!(
            sort_and_combine(&list),
            list_of(&[
                ("a-first", "2, 4"),
                ("m-mid", "3"),
                ("set-cookie", "s=1"),
                ("set-cookie", "s=2"),
                ("z-last", "1"),
            ])
        );
        // Case-insensitive reads still work after sorting.
        assert_eq!(
            get_from_list(&list, "A-FIRST"),
            Some("2, 4".to_string())
        );
    }

    #[test]
    fn headers_fetch_init_accepts_headers_instance() {
        // The `fetch()` interop (`read_init_headers` downcast)
        // copies the Headers instance's list verbatim — it must
        // NOT go through the plain-object path (a Headers object
        // has no own string-keyed properties, so that path would
        // yield zero headers). The pure property pinned here:
        // the copied list is complete and independent — mutating
        // the copy leaves the source unchanged. The live
        // downcast itself is pinned by gate check 13.
        let mut source = Vec::new();
        append_to_list(&mut source, "X-Test", "yes", HeadersGuard::None).unwrap();
        append_to_list(&mut source, "Content-Type", "text/plain", HeadersGuard::None).unwrap();
        let copied = source.clone();
        assert_eq!(copied.len(), 2);
        assert_eq!(get_from_list(&copied, "x-test"), Some("yes".to_string()));
        assert_eq!(
            get_from_list(&copied, "content-type"),
            Some("text/plain".to_string())
        );
        let mut mutated = copied.clone();
        set_in_list(&mut mutated, "x-test", "no", HeadersGuard::None).unwrap();
        assert_eq!(get_from_list(&source, "x-test"), Some("yes".to_string()));
        assert_eq!(get_from_list(&mutated, "x-test"), Some("no".to_string()));
    }
}

#[cfg(all(test, feature = "js"))]
mod guard_tests {
    use super::*;

    #[test]
    fn guard_request_silently_drops_forbidden() {
        let g = HeadersGuard::Request;
        let mut list = Vec::new();
        // Forbidden names are dropped, not errors.
        headers_append(&mut list, "Cookie", "x=1", g).unwrap();
        headers_append(&mut list, "X-HTTP-Method-Override", "TRACE", g).unwrap();
        assert!(list.is_empty());
        // The conditional rule is value-aware: DELETE survives.
        headers_append(&mut list, "X-HTTP-Method-Override", "DELETE", g).unwrap();
        assert_eq!(
            get_from_list(&list, "x-http-method-override"),
            Some("DELETE".to_string())
        );
        headers_append(&mut list, "X-Custom", "1", g).unwrap();
        assert_eq!(get_from_list(&list, "x-custom"), Some("1".to_string()));
        // A bad name still throws (validate step 1 runs first).
        assert!(headers_append(&mut list, "Bad Name", "v", g).is_err());
        // `set` on a forbidden name is a silent no-op too.
        headers_set(&mut list, "Cookie", "y=2", g).unwrap();
        assert_eq!(get_from_list(&list, "cookie"), None);
        // `delete` of a forbidden name leaves it in place.
        append_to_list(&mut list, "Cookie", "z=3", HeadersGuard::None).unwrap();
        headers_delete(&mut list, "Cookie", g).unwrap();
        assert_eq!(
            get_from_list(&list, "cookie"),
            Some("z=3".to_string())
        );
        // `delete` of an allowed name removes it.
        headers_delete(&mut list, "X-Custom", g).unwrap();
        assert_eq!(get_from_list(&list, "x-custom"), None);
    }

    #[test]
    fn guard_response_silently_drops_set_cookie() {
        let g = HeadersGuard::Response;
        let mut list = Vec::new();
        headers_append(&mut list, "Set-Cookie", "a=1", g).unwrap();
        headers_append(&mut list, "Set-Cookie2", "b=2", g).unwrap();
        assert!(list.is_empty());
        headers_append(&mut list, "X-Foo", "bar", g).unwrap();
        assert_eq!(get_from_list(&list, "x-foo"), Some("bar".to_string()));
        // `set` / `delete` of Set-Cookie are silent no-ops.
        headers_set(&mut list, "Set-Cookie", "c=3", g).unwrap();
        assert_eq!(get_from_list(&list, "set-cookie"), None);
        append_to_list(&mut list, "Set-Cookie", "d=4", HeadersGuard::None).unwrap();
        headers_delete(&mut list, "Set-Cookie", g).unwrap();
        assert_eq!(
            get_from_list(&list, "set-cookie"),
            Some("d=4".to_string())
        );
    }

    #[test]
    fn guard_no_cors_pair_and_delete_rules() {
        let g = HeadersGuard::RequestNoCors;
        let mut list = Vec::new();
        // Non-safelisted names are dropped.
        headers_append(&mut list, "X-Custom", "1", g).unwrap();
        assert!(list.is_empty());
        // Safelisted names pass.
        headers_append(&mut list, "Accept", "text/html", g).unwrap();
        assert_eq!(
            get_from_list(&list, "accept"),
            Some("text/html".to_string())
        );
        // Content-Type is pair-checked: application/json fails.
        headers_append(&mut list, "Content-Type", "application/json", g).unwrap();
        assert_eq!(get_from_list(&list, "content-type"), None);
        headers_append(&mut list, "Content-Type", "text/plain", g).unwrap();
        assert_eq!(
            get_from_list(&list, "content-type"),
            Some("text/plain".to_string())
        );
        // The COMBINED value is checked on append: text/plain
        // + application/json combines to a non-safelisted type.
        headers_append(&mut list, "Content-Type", "application/json", g).unwrap();
        assert_eq!(
            get_from_list(&list, "content-type"),
            Some("text/plain".to_string())
        );
        // `set` checks the raw new value.
        headers_set(&mut list, "Content-Type", "application/json", g).unwrap();
        assert_eq!(
            get_from_list(&list, "content-type"),
            Some("text/plain".to_string())
        );
        // `delete` of a non-safelisted name is a no-op.
        headers_delete(&mut list, "X-Custom", g).unwrap();
        headers_append(&mut list, "X-Custom", "1", HeadersGuard::None).unwrap();
        headers_delete(&mut list, "X-Custom", g).unwrap();
        assert_eq!(get_from_list(&list, "x-custom"), Some("1".to_string()));
        // `delete` of a safelisted name removes it.
        headers_delete(&mut list, "Accept", g).unwrap();
        assert_eq!(get_from_list(&list, "accept"), None);
    }

    #[test]
    fn guard_no_cors_removes_privileged_range() {
        let g = HeadersGuard::RequestNoCors;
        // A `Range` copied in (init-empty copy preserves
        // privileged headers) is removed by the NEXT
        // mutation under the no-cors guard.
        let mut list = Vec::new();
        append_to_list(&mut list, "Range", "bytes=0-99", HeadersGuard::None).unwrap();
        append_to_list(&mut list, "Accept", "text/html", HeadersGuard::None).unwrap();
        headers_append(&mut list, "Accept", "text/plain", g).unwrap();
        assert_eq!(get_from_list(&list, "range"), None);
        assert_eq!(
            get_from_list(&list, "accept"),
            Some("text/html, text/plain".to_string())
        );
        // But a `delete` of an ABSENT name returns before
        // the removal step (spec step 3), so `Range` stays.
        let mut list2 = Vec::new();
        append_to_list(&mut list2, "Range", "bytes=0-99", HeadersGuard::None).unwrap();
        headers_delete(&mut list2, "x-nope", g).unwrap();
        assert_eq!(
            get_from_list(&list2, "range"),
            Some("bytes=0-99".to_string())
        );
        // And `delete("range")` itself is allowed (privileged
        // names pass the delete name rule).
        headers_delete(&mut list2, "Range", g).unwrap();
        assert_eq!(get_from_list(&list2, "range"), None);
    }

    #[test]
    fn guard_fill_skips_forbidden_throws_on_bad_name() {
        // The constructor fill: forbidden pairs skipped,
        // bad names throw.
        let mut list = Vec::new();
        let err = fill_guarded(
            &mut list,
            vec![
                ("Cookie".to_string(), "x=1".to_string()),
                ("Bad Name".to_string(), "v".to_string()),
            ],
            HeadersGuard::Request,
        )
        .unwrap_err();
        assert!(err.contains("invalid header name"), "{err}");
        assert!(list.is_empty());
        fill_guarded(
            &mut list,
            vec![
                ("Cookie".to_string(), "x=1".to_string()),
                ("X-Ok".to_string(), "yes".to_string()),
            ],
            HeadersGuard::Request,
        )
        .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(get_from_list(&list, "x-ok"), Some("yes".to_string()));
    }
}
