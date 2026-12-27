//! Shared request-body path for `fetch()` and `XMLHttpRequest`
//! (M83 follow-up, El's direction): `bindings.rs` had grown to
//! 7,576 lines, so the body dispatch — `extract_request_body`
//! plus the default-`Content-Type` rule — moved here.
//! `bindings.rs` keeps only orchestration (`install_globals` +
//! `fetch()` registration); `xhr_bindings.rs` calls the same two
//! functions. `BlobData` and `make_array_buffer` stay in
//! `blob_bindings.rs` (they were never in `bindings.rs`).
//!
//! No statics here and no JS values are stored: the dispatch is
//! per-object `downcast_ref` in the sibling modules (see the
//! no-statics invariant in `install_globals`).

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{Context, JsError as BoaError, JsValue as BoaValue};

use crate::bindings::type_error;
use crate::runtime::HostState;

/// Extract a `fetch()` / XHR request body from a JS value
/// (M83 §3.1): `Some((bytes, default_content_type))` for a
/// supported body, `None` for no body (`undefined` / `null`),
/// `Err` for an unsupported value — the caller rejects /
/// throws `TypeError` (never stringifies to
/// `"[object Object]"`). A `None` content-type means the body
/// type carries no default (ArrayBuffer / view).
pub(crate) fn extract_request_body(
    value: &BoaValue,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<Option<(Vec<u8>, Option<String>)>, BoaError> {
    if value.is_undefined() || value.is_null() {
        return Ok(None);
    }
    // M253: a ReadableStream body is rejected explicitly —
    // no upload streaming, `duplex` not claimed, and never
    // silently stringified.
    if crate::streams_bindings::is_readable_stream(value, ctx, state) {
        return Err(type_error(
            "ReadableStream body is not supported (no upload streaming)",
        ));
    }
    if value.is_string() {
        return Ok(Some((
            value.to_string(ctx)?.to_std_string_lossy().into_bytes(),
            Some("text/plain;charset=UTF-8".to_string()),
        )));
    }
    if let Some(serialized) = crate::url_search_params::params_of(value) {
        return Ok(Some((
            serialized.into_bytes(),
            Some("application/x-www-form-urlencoded".to_string()),
        )));
    }
    if let Some(entries) = crate::form_data::form_data_of(value) {
        let (bytes, boundary) = crate::form_data::encode_multipart(&entries.borrow());
        return Ok(Some((
            bytes,
            Some(format!("multipart/form-data; boundary={boundary}")),
        )));
    }
    if let Some(blob) = crate::blob_bindings::blob_of(value) {
        let content_type = if blob.type_.is_empty() {
            None
        } else {
            Some(blob.type_.clone())
        };
        return Ok(Some((blob.bytes.as_ref().clone(), content_type)));
    }
    if let Some(bytes) = crate::blob_bindings::array_buffer_bytes(value) {
        return Ok(Some((bytes, None)));
    }
    if let Some(bytes) = crate::blob_bindings::typed_array_bytes(value, ctx) {
        return Ok(Some((bytes, None)));
    }
    Err(type_error("unsupported body type"))
}

/// Apply a body type's default `Content-Type` to `headers`
/// when a body is present and the caller did not supply one
/// (case-insensitive check; a caller-supplied value wins —
/// spec). `header_name` is the spelling the caller uses on
/// the wire: `fetch()` passes `"content-type"`, XHR passes
/// `"Content-Type"` — the move changes no wire bytes.
pub(crate) fn apply_default_content_type(
    headers: &mut Vec<(String, String)>,
    body: Option<&[u8]>,
    content_type: Option<String>,
    header_name: &str,
) {
    if body.is_none() {
        return;
    }
    let Some(content_type) = content_type else {
        return;
    };
    if !headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-type"))
    {
        headers.push((header_name.to_string(), content_type));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_content_type_added_when_absent() {
        let mut headers = vec![("Accept".to_string(), "text/html".to_string())];
        apply_default_content_type(
            &mut headers,
            Some(b"hi"),
            Some("text/plain;charset=UTF-8".to_string()),
            "content-type",
        );
        assert_eq!(headers.len(), 2);
        assert_eq!(
            headers[1],
            (
                "content-type".to_string(),
                "text/plain;charset=UTF-8".to_string()
            )
        );
    }

    #[test]
    fn caller_content_type_wins() {
        let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
        apply_default_content_type(
            &mut headers,
            Some(b"{}"),
            Some("text/plain;charset=UTF-8".to_string()),
            "content-type",
        );
        assert_eq!(headers.len(), 1);
        assert_eq!(headers[0].1, "application/json");
    }

    #[test]
    fn no_body_adds_nothing() {
        let mut headers: Vec<(String, String)> = Vec::new();
        apply_default_content_type(
            &mut headers,
            None,
            Some("text/plain;charset=UTF-8".to_string()),
            "content-type",
        );
        assert!(headers.is_empty());
    }

    #[test]
    fn no_default_adds_nothing() {
        let mut headers: Vec<(String, String)> = Vec::new();
        apply_default_content_type(&mut headers, Some(b"\x00\x01"), None, "content-type");
        assert!(headers.is_empty());
    }
}
