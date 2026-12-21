//! CDP Network-domain log (M39): what the engine fetched, in the
//! shape the CDP `Network` domain reports it.
//!
//! The engine is synchronous, so there is no live event stream:
//! every fetch appends its `requestWillBeSent` → `responseReceived`
//! → `loadingFinished` (or `loadingFailed`) triplet to a pending
//! queue, and the DevTools actor drains the queue after each engine
//! call that can fetch and broadcasts the events to sessions with
//! `Network` enabled. Events that happen while no session has
//! `Network` enabled are still recorded in the log (for
//! `Network.getResponseBody`) but are never re-broadcast — Chrome
//! only sends events to subscribers.
//!
//! Honesty rules, all deliberate:
//! - A redirect reuses ONE requestId; the N+1-th
//!   `requestWillBeSent` carries the previous hop as
//!   `redirectResponse` (verified against the Playwright driver's
//!   `_handleRequestRedirect` — same requestId, redirectResponse
//!   on the later event).
//! - `encodedDataLength` is the body length actually received.
//!   Hyper does not decompress, so there is no separate
//!   wire-vs-decoded length to report.
//! - `fromDiskCache` is always `false`: Veyra's cache is
//!   in-memory, never disk.
//! - `statusText` comes only from the small table below; any
//!   status outside it reports `""` — never guessed.
//! - `loadingFailed.errorText` is a real Chrome `net::ERR_*`
//!   name, mapped from `NetError` by `veyra_net::net_error_text`
//!   (verified: the driver stores `errorText` verbatim as the
//!   request's failure text).
//! - `data:` URLs are never emitted: the driver skips them too,
//!   and no network fetch happened.
//! - Duplicate response headers collapse last-wins in the header
//!   objects (recorded limitation, plan §8).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use veyra_net::{net_error_text, NetError, RedirectHop};
use veyra_net::decode::{decode_body, is_text_mime};
use veyra_resource::{encode_base64, LoadedResource, ResourceError};

/// Total body bytes retained for `Network.getResponseBody` per
/// document (same 32 MiB cap as the resource loader). A body that
/// would overflow the cap is NOT stored and `getResponseBody`
/// honestly errors `"body not retained"`.
pub const NETWORK_STORE_CAP_BYTES: usize = 32 * 1024 * 1024;

/// Monotonic request ids (`"req-N"`). The document request does
/// NOT use one — its requestId is the navigation's loaderId.
static NEXT_REQUEST_ID: AtomicU64 = AtomicU64::new(1);

/// Mint a fresh subresource / `fetch()` request id.
pub fn next_request_id() -> String {
    // M202 H12: random per-process seed offset.
    static SEED: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let seed = *SEED.get_or_init(|| (veyra_core::random_u64() & ((1u64 << 39) - 1)) | (1u64 << 38));
    format!("req-{}", seed + NEXT_REQUEST_ID.fetch_add(1, Ordering::SeqCst))
}

/// Wall-clock seconds since the Unix epoch, as CDP `timestamp` /
/// `wallTime` (consistent with the existing Page events, which
/// use the same `epoch_now` in the DevTools server).
pub fn epoch_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Standard HTTP reason phrases, for `statusText` in
/// `responseReceived` / `redirectResponse`. Only the codes in
/// this table are reported; anything else is `""` — never
/// guessed from the status number.
pub fn status_text(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        418 => "I'm a teapot",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "",
    }
}

/// Media type of a header list: `content-type` lowercased,
/// parameters stripped, `""` when absent.
pub fn content_type_of(headers: &[(String, String)]) -> String {
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("content-type") {
            return value
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
        }
    }
    String::new()
}

/// The CDP resource type of a fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkKind {
    Document,
    Stylesheet,
    Script,
    Image,
    Fetch,
}

impl NetworkKind {
    /// The CDP `type` string.
    pub fn type_str(self) -> &'static str {
        match self {
            NetworkKind::Document => "Document",
            NetworkKind::Stylesheet => "Stylesheet",
            NetworkKind::Script => "Script",
            NetworkKind::Image => "Image",
            NetworkKind::Fetch => "Fetch",
        }
    }

    /// `request.initialPriority` (Chrome's values for these
    /// kinds; Veyra issues GETs only, so there is no
    /// method-dependent variation).
    pub fn initial_priority(self) -> &'static str {
        match self {
            NetworkKind::Document => "VeryHigh",
            NetworkKind::Stylesheet | NetworkKind::Script | NetworkKind::Fetch => "High",
            NetworkKind::Image => "Low",
        }
    }

    /// `requestWillBeSent.initiator.type`. The driver only reads
    /// it when interception is on; the values are Chrome's:
    /// subresources are parser-discovered, the document and
    /// `fetch()` are not.
    pub fn initiator_type(self) -> &'static str {
        match self {
            NetworkKind::Stylesheet | NetworkKind::Script | NetworkKind::Image => "parser",
            NetworkKind::Document | NetworkKind::Fetch => "other",
        }
    }

    /// The BiDi `Network.Request.destination` for this kind
    /// (M59): Chrome's values — `fetch()` reports `""` (the
    /// spec's empty destination for requests with no fetch
    /// destination).
    pub fn destination(self) -> &'static str {
        match self {
            NetworkKind::Document => "document",
            NetworkKind::Stylesheet => "style",
            NetworkKind::Script => "script",
            NetworkKind::Image => "image",
            NetworkKind::Fetch => "",
        }
    }
}

/// One CDP Network event, ready to serialize. `frameId` is NOT
/// carried here — the DevTools server injects it from the target
/// id when forwarding (the engine does not know target ids).
#[derive(Debug, Clone)]
pub enum NetworkEvent {
    RequestWillBeSent {
        request_id: String,
        loader_id: String,
        document_url: String,
        url: String,
        method: String,
        headers: Vec<(String, String)>,
        /// The request body length (M65): 0 for a GET, the byte
        /// length for a POST. The CDP serializer ignores it (the
        /// CDP request object has no body-size field); the BiDi
        /// conversion reports it as `request.bodySize`.
        request_body_len: usize,
        kind: NetworkKind,
        /// The previous hop's response, on the 2nd+ event of a
        /// redirect chain (`None` on the first).
        redirect_response: Option<Value>,
        /// The BiDi redirect hop index (M59): 0 for the first
        /// request, 1 for the first redirect hop, and so on.
        /// Computed once at emission — the engine is the only
        /// place that knows the chain — so a BiDi conversion
        /// (which runs once per connected session) stays a pure
        /// function of the event.
        redirect_count: u32,
        timestamp: f64,
        wall_time: f64,
    },
    ResponseReceived {
        request_id: String,
        loader_id: String,
        kind: NetworkKind,
        response: Value,
        /// The redirect hop this response belongs to (M59) — the
        /// same index as the `requestWillBeSent` that fetched it.
        redirect_count: u32,
        /// The negotiated HTTP version of this response
        /// (`"http/1.1"` / `"http/2"`, M59) — threaded from the
        /// transport, never guessed (except the documented
        /// approximations in `record_document_from_memory` and
        /// the interception-fulfill path).
        protocol: String,
        /// True when the body came from the in-memory cache
        /// (fresh hit or 304 revalidation) (M59). CDP's
        /// `fromDiskCache` stays `false` for these — that field
        /// means disk, and Veyra's cache is memory-only.
        from_cache: bool,
        timestamp: f64,
    },
    LoadingFinished {
        request_id: String,
        encoded_data_length: usize,
        /// The final response (M59) — the same object the final
        /// `responseReceived` carried. BiDi's
        /// `responseCompleted` needs the response, and this event
        /// is the only one that says loading is done; carrying
        /// it here keeps the BiDi conversion a pure function of
        /// the event instead of a stateful lookup.
        response: Value,
        /// The redirect hop that finished (M59) — `hops.len()`
        /// for a chain, 0 for a direct fetch.
        redirect_count: u32,
        /// The final response's negotiated version + cache flag
        /// (M59) — the same values the final `responseReceived`
        /// carries, so `responseCompleted` reports them too.
        protocol: String,
        from_cache: bool,
        /// The fetch kind (M59) — `responseCompleted`'s
        /// `request` object needs its `destination`.
        kind: NetworkKind,
        timestamp: f64,
    },
    LoadingFailed {
        request_id: String,
        kind: NetworkKind,
        error_text: String,
        /// The URL of the failed request (M59) — BiDi's
        /// `fetchError` carries the full `request` object, and
        /// this event is the only one that knows the URL.
        url: String,
        /// The redirect hop that failed (M59) — 0 in practice:
        /// the failure path retains no hops (pre-existing M39
        /// behaviour), and its `requestWillBeSent` is hop 0.
        redirect_count: u32,
        timestamp: f64,
    },
}

impl NetworkEvent {
    /// The request id this event belongs to (all four variants
    /// carry one) — used by the BiDi routing index (M59).
    pub fn request_id(&self) -> &str {
        match self {
            NetworkEvent::RequestWillBeSent { request_id, .. }
            | NetworkEvent::ResponseReceived { request_id, .. }
            | NetworkEvent::LoadingFinished { request_id, .. }
            | NetworkEvent::LoadingFailed { request_id, .. } => request_id,
        }
    }

    /// The CDP method name for this event.
    pub fn method(&self) -> &'static str {
        match self {
            NetworkEvent::RequestWillBeSent { .. } => "Network.requestWillBeSent",
            NetworkEvent::ResponseReceived { .. } => "Network.responseReceived",
            NetworkEvent::LoadingFinished { .. } => "Network.loadingFinished",
            NetworkEvent::LoadingFailed { .. } => "Network.loadingFailed",
        }
    }

    /// Serialize the event's `params` (the server wraps it with
    /// `method` + `sessionId` and injects `frameId` here).
    pub fn to_json(&self, frame_id: &str) -> Value {
        match self {
            NetworkEvent::RequestWillBeSent {
                request_id,
                loader_id,
                document_url,
                url,
                method,
                headers,
                kind,
                redirect_response,
                timestamp,
                wall_time,
                ..
            } => {
                let mut params = json!({
                    "requestId": request_id,
                    "loaderId": loader_id,
                    "documentURL": document_url,
                    "request": {
                        "url": url,
                        "method": method,
                        "headers": headers_object(headers),
                        "initialPriority": kind.initial_priority(),
                    },
                    "timestamp": timestamp,
                    "wallTime": wall_time,
                    "initiator": { "type": kind.initiator_type() },
                    "type": kind.type_str(),
                    "frameId": frame_id,
                    "hasUserGesture": false,
                });
                if let Some(redirect_response) = redirect_response {
                    params
                        .as_object_mut()
                        .expect("requestWillBeSent params is an object")
                        .insert(
                            "redirectResponse".to_string(),
                            redirect_response.clone(),
                        );
                }
                params
            }
            NetworkEvent::ResponseReceived {
                request_id,
                loader_id,
                kind,
                response,
                timestamp,
                ..
            } => json!({
                "requestId": request_id,
                "loaderId": loader_id,
                "timestamp": timestamp,
                "type": kind.type_str(),
                "response": response,
                "frameId": frame_id,
            }),
            NetworkEvent::LoadingFinished {
                request_id,
                encoded_data_length,
                timestamp,
                ..
            } => json!({
                "requestId": request_id,
                "timestamp": timestamp,
                "encodedDataLength": encoded_data_length,
            }),
            NetworkEvent::LoadingFailed {
                request_id,
                kind,
                error_text,
                timestamp,
                ..
            } => json!({
                "requestId": request_id,
                "timestamp": timestamp,
                "type": kind.type_str(),
                "errorText": error_text,
                "canceled": false,
            }),
        }
    }
}

/// Header list → CDP header object. Original casing is kept;
/// duplicate names collapse last-wins (recorded limitation).
fn headers_object(headers: &[(String, String)]) -> Value {
    let mut map = serde_json::Map::new();
    for (name, value) in headers {
        map.insert(name.clone(), Value::String(value.clone()));
    }
    Value::Object(map)
}

/// The `response` object shared by `responseReceived` and
/// `redirectResponse`. `fromDiskCache` is always `false`:
/// Veyra's cache is in-memory, never disk — a memory-cache hit
/// is not a disk-cache hit, and Chrome has no `fromMemoryCache`
/// field here.
fn response_json(
    url: &str,
    status: u16,
    headers: &[(String, String)],
    mime_type: &str,
    encoded_data_length: usize,
) -> Value {
    json!({
        "url": url,
        "status": status,
        "statusText": status_text(status),
        "headers": headers_object(headers),
        "mimeType": mime_type,
        "fromDiskCache": false,
        "encodedDataLength": encoded_data_length,
    })
}

/// One recorded fetch, for `Network.getResponseBody` lookup by
/// requestId. `body` is `None` when the body was not retained
/// (over the store cap) or when no response was received.
/// M65: `method` is the request method (`"GET"` for documents
/// and subresources; the real method for a JS `fetch()`), and
/// `request_body` is the request body (`Some` only for a POST —
/// a GET's body is empty, `None` here, and `get_request_body`
/// reports it as empty bytes).
#[derive(Debug, Clone)]
pub struct NetworkRecord {
    pub request_id: String,
    pub url: String,
    pub kind: NetworkKind,
    pub status: Option<u16>,
    pub body: Option<Vec<u8>>,
    pub encoded_data_length: usize,
    pub method: String,
    pub request_body: Option<Vec<u8>>,
    /// The raw `Content-Type` response header value (with
    /// parameters, so the charset survives) for
    /// `get_response_body_decoded` (M147). `None` when no
    /// response was received (failure records) or the
    /// response had no Content-Type (inline documents).
    pub content_type: Option<String>,
}

/// Why `get_response_body` cannot return a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseBodyError {
    /// No record with this requestId (never fetched, or the
    /// store was emptied by a later navigation).
    UnknownRequest,
    /// The request is known but its body was not retained (over
    /// the store cap, or no response was received).
    NotRetained,
}

/// A fetch the JS hooks observed (`fetch()` or a module import),
/// pushed into a shared sink because the hooks cannot borrow the
/// engine. `after_js` drains the sink into the log after every
/// JS entry point.
/// M65: `method` + `request_body` are the request method and
/// body (GET / `None` for a module import; the real method +
/// body for a JS `fetch()`).
#[derive(Debug, Clone)]
pub struct NetworkFetchRecord {
    pub request_id: String,
    pub url: String,
    pub final_url: String,
    pub document_url: String,
    pub kind: NetworkKind,
    pub method: String,
    pub request_body: Option<Vec<u8>>,
    pub status: Option<u16>,
    pub headers: Vec<(String, String)>,
    pub mime_type: String,
    /// `Some` on a received response (possibly empty); `None`
    /// when no response was received.
    pub body: Option<Vec<u8>>,
    pub redirects: Vec<RedirectHop>,
    /// `Some(net::ERR_*)` on a failed fetch; `None` on success.
    pub error_text: Option<String>,
    /// The negotiated HTTP version of the received response
    /// (`"http/1.1"` / `"http/2"`, M59) — read on the success
    /// path only; empty on the failure path (unused there: a
    /// failed fetch with a response emits its chain from
    /// `http_response`, not from these fields).
    pub version: String,
    /// True when the response came from the in-memory cache
    /// (M59) — same caveat as `version`.
    pub from_cache: bool,
    /// The received HTTP response on a failed fetch that DID
    /// receive one (4xx/5xx, content-type rejection, over-cap
    /// body): the log emits `responseReceived` +
    /// `loadingFinished` from it instead of `loadingFailed`.
    /// `None` when no response was received.
    pub http_response: Option<veyra_net::HttpResponse>,
}

/// The per-document network log: records by requestId plus the
/// pending CDP event queue. Emptied on every navigation.
#[derive(Debug, Default)]
pub struct NetworkLog {
    records: Vec<NetworkRecord>,
    pending: Vec<NetworkEvent>,
    stored_bytes: usize,
}

impl NetworkLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Empty records + pending events + the byte counter. Called
    /// at the start of every navigation / document load.
    pub fn clear(&mut self) {
        self.records.clear();
        self.pending.clear();
        self.stored_bytes = 0;
    }

    /// Drain the pending CDP events (the actor broadcasts them).
    pub fn take_pending_events(&mut self) -> Vec<NetworkEvent> {
        std::mem::take(&mut self.pending)
    }

    /// Body lookup for `Network.getResponseBody`. The `bool` is
    /// `base64Encoded`: `true` when the body is not valid UTF-8
    /// (Chrome returns the base64 form then).
    pub fn get_response_body(
        &self,
        request_id: &str,
    ) -> Result<(Vec<u8>, bool), ResponseBodyError> {
        let record = self
            .records
            .iter()
            .find(|r| r.request_id == request_id)
            .ok_or(ResponseBodyError::UnknownRequest)?;
        let body = record.body.as_ref().ok_or(ResponseBodyError::NotRetained)?;
        let base64 = std::str::from_utf8(body).is_err();
        Ok((body.clone(), base64))
    }

    /// Decoded body lookup for `Network.getResponseBody` (M147):
    /// the raw-bytes form above, decoded per the record's
    /// `Content-Type` when the body is textual — valid UTF-8
    /// bodies decode as themselves; invalid-UTF-8 TEXT bodies
    /// decode via the charset rules (windows-1252 fallback);
    /// non-text bodies keep the base64 form (`true`). The
    /// record keeps the response headers, so the charset is
    /// available here. (Request bodies have no retained
    /// content-type — `get_request_body` stays lossy.)
    pub fn get_response_body_decoded(
        &self,
        request_id: &str,
    ) -> Result<(String, bool), ResponseBodyError> {
        let record = self
            .records
            .iter()
            .find(|r| r.request_id == request_id)
            .ok_or(ResponseBodyError::UnknownRequest)?;
        let body = record.body.as_ref().ok_or(ResponseBodyError::NotRetained)?;
        if std::str::from_utf8(body).is_ok() {
            return Ok((String::from_utf8_lossy(body).into_owned(), false));
        }
        // Invalid UTF-8: decode only when the retained
        // Content-Type says the body is textual; a binary
        // body (or one with no retained type) keeps the
        // base64 form.
        let content_type = record.content_type.as_deref();
        let essence = content_type
            .map(|ct| {
                ct.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase()
            })
            .unwrap_or_default();
        if !is_text_mime(&essence) {
            return Ok((encode_base64(body), true));
        }
        Ok((decode_body(body, content_type, false), false))
    }

    /// Request-body lookup for `network.getData` with
    /// `dataType: "request"` (M65). A known request always
    /// yields bytes: a GET's body is empty (`vec![]`), never an
    /// error — only an unknown id errors. The `bool` is
    /// `base64Encoded`, same rule as `get_response_body`.
    pub fn get_request_body(
        &self,
        request_id: &str,
    ) -> Result<(Vec<u8>, bool), ResponseBodyError> {
        let record = self
            .records
            .iter()
            .find(|r| r.request_id == request_id)
            .ok_or(ResponseBodyError::UnknownRequest)?;
        let body = record.request_body.clone().unwrap_or_default();
        let base64 = std::str::from_utf8(&body).is_err();
        Ok((body, base64))
    }

    /// Store a body if it fits the per-document cap; `None`
    /// when it does not (the events are still emitted — only
    /// the retained body is missing).
    fn store_body(&mut self, body: Vec<u8>) -> Option<Vec<u8>> {
        if self.stored_bytes + body.len() > NETWORK_STORE_CAP_BYTES {
            return None;
        }
        self.stored_bytes += body.len();
        Some(body)
    }

    /// Emit ONE `requestWillBeSent` (method + body length from
    /// the caller — the M39 shape, extended by M65): the first
    /// event of a chain. Split out of `emit_chain` (M50) so the
    /// engine can emit it *before* the interception hook is
    /// consulted — the driver buffers a pause whose willBeSent
    /// has not arrived, and the engine cannot emit it while
    /// blocked in the hook, so the order is load-bearing.
    fn emit_started(
        &mut self,
        request_id: &str,
        loader_id: &str,
        document_url: &str,
        kind: NetworkKind,
        requested_url: &str,
        method: &str,
        request_body_len: usize,
    ) {
        let now = epoch_now();
        self.pending.push(NetworkEvent::RequestWillBeSent {
            request_id: request_id.to_string(),
            loader_id: loader_id.to_string(),
            document_url: document_url.to_string(),
            url: requested_url.to_string(),
            method: method.to_string(),
            headers: vec![],
            request_body_len,
            kind,
            redirect_response: None,
            // The first request of a chain is always hop 0 (M59).
            redirect_count: 0,
            timestamp: now,
            wall_time: now,
        });
    }

    /// Emit everything AFTER the first `requestWillBeSent` of a
    /// chain: one `responseReceived` per redirect hop, one
    /// `requestWillBeSent` per hop URL after the first (carrying
    /// the previous hop as `redirectResponse`), then the final
    /// `responseReceived` + `loadingFinished`. All events share
    /// the ONE `request_id`. With no hops this is just the final
    /// response + finished. `emit_started` + `emit_rest` is
    /// exactly `emit_chain`'s output, split at the first event.
    #[allow(clippy::too_many_arguments)]
    fn emit_rest(
        &mut self,
        request_id: &str,
        loader_id: &str,
        document_url: &str,
        kind: NetworkKind,
        final_url: &str,
        hops: &[RedirectHop],
        final_status: u16,
        final_headers: &[(String, String)],
        final_mime_type: &str,
        final_len: usize,
        // M59: the FINAL response's negotiated version + cache
        // flag. Each hop reports its own `hop.version`
        // (network responses are never cached).
        protocol: &str,
        from_cache: bool,
    ) {
        let now = epoch_now();
        // Assigned on the first hop, read in the same iteration —
        // no initializer: the `None` it started with was dead.
        let mut redirect_response: Option<Value>;
        for (i, hop) in hops.iter().enumerate() {
            let hop_response = response_json(
                &hop.url,
                hop.status,
                &hop.headers,
                &content_type_of(&hop.headers),
                0,
            );
            self.pending.push(NetworkEvent::ResponseReceived {
                request_id: request_id.to_string(),
                loader_id: loader_id.to_string(),
                kind,
                response: hop_response.clone(),
                // This hop's response belongs to the request
                // that fetched the hop URL — hop index `i` (M59).
                redirect_count: i as u32,
                protocol: hop.version.clone(),
                from_cache: false,
                timestamp: now,
            });
            redirect_response = Some(hop_response);
            // The next request URL: the next hop's URL, or the
            // final URL after the last hop.
            let next_url = hops
                .get(i + 1)
                .map(|h| h.url.as_str())
                .unwrap_or(final_url);
            self.pending.push(NetworkEvent::RequestWillBeSent {
                request_id: request_id.to_string(),
                loader_id: loader_id.to_string(),
                document_url: document_url.to_string(),
                url: next_url.to_string(),
                method: "GET".to_string(),
                headers: vec![],
                // M65: a redirect hop's RWS keeps GET with no
                // body (plan §3.12 — redirect-after-POST is a
                // follow-up; the record keeps the original
                // method).
                request_body_len: 0,
                kind,
                redirect_response: redirect_response.take(),
                // The request for the next URL is hop `i + 1`
                // (M59).
                redirect_count: (i + 1) as u32,
                timestamp: now,
                wall_time: now,
            });
        }
        let final_response = response_json(
            final_url,
            final_status,
            final_headers,
            final_mime_type,
            final_len,
        );
        self.pending.push(NetworkEvent::ResponseReceived {
            request_id: request_id.to_string(),
            loader_id: loader_id.to_string(),
            kind,
            response: final_response.clone(),
            // The final response belongs to the last hop (M59).
            redirect_count: hops.len() as u32,
            protocol: protocol.to_string(),
            from_cache,
            timestamp: now,
        });
        self.pending.push(NetworkEvent::LoadingFinished {
            request_id: request_id.to_string(),
            encoded_data_length: final_len,
            response: final_response,
            redirect_count: hops.len() as u32,
            protocol: protocol.to_string(),
            from_cache,
            kind,
            timestamp: now,
        });
    }

    /// Emit the full chain for one successful fetch: one
    /// `requestWillBeSent` per request URL (the 2nd+ carries the
    /// previous hop as `redirectResponse`), one
    /// `responseReceived` per hop, then the final
    /// `responseReceived` + `loadingFinished`. All events share
    /// the ONE `request_id`. The request URLs, in order, are the
    /// hop URLs followed by the final URL (the first hop's URL
    /// is the requested URL). Hop bodies are never read by the
    /// client, so their `encodedDataLength` is honestly 0.
    #[allow(clippy::too_many_arguments)]
    fn emit_chain(
        &mut self,
        request_id: &str,
        loader_id: &str,
        document_url: &str,
        kind: NetworkKind,
        requested_url: &str,
        final_url: &str,
        hops: &[RedirectHop],
        final_status: u16,
        final_headers: &[(String, String)],
        final_mime_type: &str,
        final_len: usize,
        protocol: &str,
        from_cache: bool,
        method: &str,
        request_body_len: usize,
    ) {
        self.emit_started(
            request_id,
            loader_id,
            document_url,
            kind,
            requested_url,
            method,
            request_body_len,
        );
        self.emit_rest(
            request_id,
            loader_id,
            document_url,
            kind,
            final_url,
            hops,
            final_status,
            final_headers,
            final_mime_type,
            final_len,
            protocol,
            from_cache,
        );
    }

    /// Record + emit ONLY the `requestWillBeSent` of a request
    /// (M50): the engine calls this *before* consulting the
    /// interception hook, so the driver can pair the pause that
    /// follows. The rest of the chain is emitted by the
    /// `record_*` calls after the fetch. No `NetworkRecord` is
    /// stored yet — there is no response to retain.
    pub fn record_request_started(
        &mut self,
        request_id: &str,
        loader_id: &str,
        document_url: &str,
        kind: NetworkKind,
        requested_url: &str,
        method: &str,
        request_body_len: usize,
    ) {
        self.emit_started(
            request_id,
            loader_id,
            document_url,
            kind,
            requested_url,
            method,
            request_body_len,
        );
    }

    /// Emit `requestWillBeSent` + `loadingFailed` for a fetch
    /// that received no response.
    fn emit_failed(
        &mut self,
        request_id: &str,
        loader_id: &str,
        document_url: &str,
        kind: NetworkKind,
        requested_url: &str,
        error_text: &str,
        method: &str,
        request_body_len: usize,
    ) {
        self.emit_started(
            request_id,
            loader_id,
            document_url,
            kind,
            requested_url,
            method,
            request_body_len,
        );
        self.emit_failed_rest(request_id, kind, error_text, requested_url);
    }

    /// Emit ONLY the `loadingFailed` of a failed fetch (M50):
    /// the `requestWillBeSent` was already emitted by
    /// `record_request_started` before the hook.
    fn emit_failed_rest(
        &mut self,
        request_id: &str,
        kind: NetworkKind,
        error_text: &str,
        url: &str,
    ) {
        let now = epoch_now();
        self.pending.push(NetworkEvent::LoadingFailed {
            request_id: request_id.to_string(),
            kind,
            error_text: error_text.to_string(),
            url: url.to_string(),
            // The failed request is hop 0: the failure path
            // retains no hops (M59).
            redirect_count: 0,
            timestamp: now,
        });
    }

    /// Record a successfully fetched document. `request_id` IS
    /// the loader id; `resp` is the final response (its
    /// `redirects` carry the hops). The body is retained for
    /// `getResponseBody` when it fits the store cap. Call AFTER
    /// `load_html` returns — so the event block is PREPENDED at
    /// position 0 (document first, subresources after), because
    /// the subresources were recorded during the load.
    pub fn record_document_ok(
        &mut self,
        resp: &veyra_net::HttpResponse,
        loader_id: &str,
        document_url: &str,
        // M66: a form POST navigation is a document navigation
        // with a method + body — the record carries them (the
        // `getData {dataType: "request"}` arm reads the body).
        method: &str,
        request_body: Option<&[u8]>,
    ) {
        let body = self.store_body(resp.body.clone());
        self.records.push(NetworkRecord {
            request_id: loader_id.to_string(),
            url: resp.final_url.clone(),
            kind: NetworkKind::Document,
            status: Some(resp.status),
            body,
            encoded_data_length: resp.body.len(),
            method: method.to_string(),
            request_body: request_body.map(|b| b.to_vec()),
            content_type: resp.header("content-type").map(|v| v.to_string()),
        });
        let before = self.pending.len();
        self.emit_chain(
            loader_id,
            loader_id,
            document_url,
            NetworkKind::Document,
            &resp
                .redirects
                .first()
                .map(|h| h.url.clone())
                .unwrap_or_else(|| resp.final_url.clone()),
            &resp.final_url,
            &resp.redirects,
            resp.status,
            &resp.headers,
            &resp.content_type().unwrap_or_default(),
            resp.body.len(),
            &resp.version,
            resp.from_cache,
            // M66: the navigation's real method + body length
            // (a document navigation is not always a GET — the
            // M65 comment it replaces said it was).
            method,
            request_body.map(|b| b.len()).unwrap_or(0),
        );
        // Prepend the document block ahead of the subresource
        // events recorded during `load_html`.
        let block: Vec<NetworkEvent> = self.pending.drain(before..).collect();
        self.pending.splice(0..0, block);
    }

    /// Record a successfully fetched document whose
    /// `requestWillBeSent` was already emitted (M50 intercepted
    /// path): store the record and emit the REST of the chain
    /// (hop responses + final response + finished) — never a
    /// second willBeSent. Unlike `record_document_ok` this does
    /// NOT prepend: the caller fires the events live (or stashes
    /// them) before `load_html` clears the log, so position is
    /// the caller's job.
    pub fn record_document_response(
        &mut self,
        resp: &veyra_net::HttpResponse,
        loader_id: &str,
        document_url: &str,
        // M66: the navigation's real method + body (see
        // `record_document_ok`).
        method: &str,
        request_body: Option<&[u8]>,
    ) {
        let body = self.store_body(resp.body.clone());
        self.records.push(NetworkRecord {
            request_id: loader_id.to_string(),
            url: resp.final_url.clone(),
            kind: NetworkKind::Document,
            status: Some(resp.status),
            body,
            encoded_data_length: resp.body.len(),
            method: method.to_string(),
            request_body: request_body.map(|b| b.to_vec()),
            content_type: resp.header("content-type").map(|v| v.to_string()),
        });
        self.emit_rest(
            loader_id,
            loader_id,
            document_url,
            NetworkKind::Document,
            &resp.final_url,
            &resp.redirects,
            resp.status,
            &resp.headers,
            &resp.content_type().unwrap_or_default(),
            resp.body.len(),
            &resp.version,
            resp.from_cache,
        );
    }

    /// Record a document fetch that failed after its
    /// `requestWillBeSent` was already emitted (M50 intercepted
    /// path): store the record and emit ONLY `loadingFailed`.
    pub fn record_document_failed_rest(
        &mut self,
        url: &str,
        err: &NetError,
        loader_id: &str,
        // M66: the navigation's real method + body (see
        // `record_document_ok`).
        method: &str,
        request_body: Option<&[u8]>,
    ) {
        self.records.push(NetworkRecord {
            request_id: loader_id.to_string(),
            url: url.to_string(),
            kind: NetworkKind::Document,
            status: None,
            body: None,
            encoded_data_length: 0,
            method: method.to_string(),
            request_body: request_body.map(|b| b.to_vec()),
            content_type: None,
        });
        self.emit_failed_rest(
            loader_id,
            NetworkKind::Document,
            net_error_text(err),
            url,
        );
    }

    /// Store ONLY the document body record (no events).
    /// M44: when a navigation hook is installed, the document
    /// triplet is fired live BEFORE `load_html` (which clears
    /// the log) — this re-stores the body afterwards so
    /// `getResponseBody(document)` keeps working. The events
    /// are NOT re-emitted: the post-call drain must not
    /// re-broadcast what already went live.
    pub fn record_document_body(
        &mut self,
        resp: &veyra_net::HttpResponse,
        loader_id: &str,
        // M66: the navigation's real method + body (see
        // `record_document_ok`).
        method: &str,
        request_body: Option<&[u8]>,
    ) {
        let body = self.store_body(resp.body.clone());
        self.records.push(NetworkRecord {
            request_id: loader_id.to_string(),
            url: resp.final_url.clone(),
            kind: NetworkKind::Document,
            status: Some(resp.status),
            body,
            encoded_data_length: resp.body.len(),
            method: method.to_string(),
            request_body: request_body.map(|b| b.to_vec()),
            content_type: resp.header("content-type").map(|v| v.to_string()),
        });
    }

    /// Record a stored-history document as if served from
    /// memory (M52): a traversal to an `http(s)` entry whose
    /// HTML is still in the 20-entry store performs NO fetch —
    /// but the Playwright driver only builds its navigation
    /// response when it sees the document's `requestWillBeSent`
    /// with `requestId == loaderId` and `type == "Document"`
    /// BEFORE the commit (`Page.frameNavigated`, at DCL).
    /// Without the triplet the traversal still lands, yet
    /// `page.goBack()` returns `null` (proven by the failing
    /// Gate 1 run + the driver audit: `waitForNavigation`
    /// resolves with a `newDocument` whose `request` is
    /// undefined). Chrome serves a history traversal from its
    /// cache with the same triplet, so this is the honest CDP
    /// shape for a memory-served document: status 200,
    /// `text/html`, the stored bytes as the body (so
    /// `Network.getResponseBody` works). Like
    /// `record_document_ok` the block is PREPENDED ahead of
    /// the subresource events recorded during the load.
    ///
    /// Local schemes (`about:blank`, `data:`, `veyra:home`)
    /// get NO triplet — Chrome fires no document request for
    /// them either, and the driver's `goBack()` to one returns
    /// `null` while still navigating (same as
    /// `page.goto('about:blank')`); the engine therefore never
    /// calls this for them.
    pub fn record_document_from_memory(&mut self, url: &str, html: &str, loader_id: &str) {
        let body = self.store_body(html.as_bytes().to_vec());
        self.records.push(NetworkRecord {
            request_id: loader_id.to_string(),
            url: url.to_string(),
            kind: NetworkKind::Document,
            status: Some(200),
            body,
            encoded_data_length: html.len(),
            method: "GET".to_string(),
            request_body: None,
            content_type: None,
        });
        let before = self.pending.len();
        self.emit_chain(
            loader_id,
            loader_id,
            url,
            NetworkKind::Document,
            url,
            url,
            &[],
            200,
            &[("content-type".to_string(), "text/html".to_string())],
            "text/html",
            html.len(),
            // M59: the only fabricated protocol in the milestone.
            // The M52 store keeps HTML only — no version was ever
            // retained — so the memory-served triplet reports
            // `"http/1.1"` with `from_cache: true` (Chrome serves
            // a history traversal from its cache the same way).
            "http/1.1",
            true,
            // M65: a memory-served document is a GET with no
            // body.
            "GET",
            0,
        );
        // Prepend the document block ahead of the subresource
        // events recorded during `load_html`.
        let block: Vec<NetworkEvent> = self.pending.drain(before..).collect();
        self.pending.splice(0..0, block);
    }

    /// Store ONLY the body record of a memory-served document
    /// (M52): the mirror of `record_document_body` for the
    /// live path — the triplet is fired live BEFORE `load_html`
    /// (which clears the log), so the body is re-stored
    /// afterwards; the events are NOT re-emitted.
    pub fn record_document_body_from_memory(&mut self, url: &str, html: &str, loader_id: &str) {
        let body = self.store_body(html.as_bytes().to_vec());
        self.records.push(NetworkRecord {
            request_id: loader_id.to_string(),
            url: url.to_string(),
            kind: NetworkKind::Document,
            status: Some(200),
            body,
            encoded_data_length: html.len(),
            method: "GET".to_string(),
            request_body: None,
            content_type: None,
        });
    }

    /// Record a document fetch that failed before any response
    /// (DNS / connect / TLS / timeout / too many redirects).
    pub fn record_document_failed(
        &mut self,
        url: &str,
        err: &NetError,
        loader_id: &str,
        document_url: &str,
        // M66: the navigation's real method + body (see
        // `record_document_ok`).
        method: &str,
        request_body: Option<&[u8]>,
    ) {
        self.records.push(NetworkRecord {
            request_id: loader_id.to_string(),
            url: url.to_string(),
            kind: NetworkKind::Document,
            status: None,
            body: None,
            encoded_data_length: 0,
            method: method.to_string(),
            request_body: request_body.map(|b| b.to_vec()),
            content_type: None,
        });
        self.emit_failed(
            loader_id,
            loader_id,
            document_url,
            NetworkKind::Document,
            url,
            net_error_text(err),
            method,
            request_body.map(|b| b.len()).unwrap_or(0),
        );
    }

    /// Record a successfully fetched subresource. `data:` URLs
    /// are skipped (no network fetch happened; the driver skips
    /// them too). M50: a pre-minted `loaded.request_id` means the
    /// engine already emitted the `requestWillBeSent` before the
    /// hook — emit only the rest of the chain. `None` is the old
    /// path: mint fresh + emit the full chain.
    pub fn record_loaded(
        &mut self,
        loaded: &LoadedResource,
        kind: NetworkKind,
        loader_id: &str,
        document_url: &str,
    ) {
        if is_data_url(&loaded.url) {
            return;
        }
        let (request_id, started) = match &loaded.request_id {
            Some(id) => (id.clone(), true),
            None => (next_request_id(), false),
        };
        let body = self.store_body(loaded.body.clone());
        self.records.push(NetworkRecord {
            request_id: request_id.clone(),
            url: loaded.final_url.clone(),
            kind,
            status: Some(loaded.status),
            body,
            encoded_data_length: loaded.body.len(),
            method: "GET".to_string(),
            request_body: None,
            content_type: loaded.header("content-type").map(|v| v.to_string()),
        });
        if started {
            self.emit_rest(
                &request_id,
                loader_id,
                document_url,
                kind,
                &loaded.final_url,
                &loaded.redirects,
                loaded.status,
                &loaded.headers,
                &loaded.content_type,
                loaded.body.len(),
                &loaded.version,
                loaded.from_cache,
            );
        } else {
            self.emit_chain(
                &request_id,
                loader_id,
                document_url,
                kind,
                &loaded.url,
                &loaded.final_url,
                &loaded.redirects,
                loaded.status,
                &loaded.headers,
                &loaded.content_type,
                loaded.body.len(),
                &loaded.version,
                loaded.from_cache,
                // M65: a subresource is always a GET with no
                // body.
                "GET",
                0,
            );
        }
    }

    /// Shared chain for a fetch that received an HTTP response
    /// but whose body the caller refused to USE (4xx/5xx,
    /// content-type rejection, over-cap): record + emit the
    /// response chain from `resp`. M50 `started`: the
    /// `requestWillBeSent` was already emitted before the hook —
    /// emit only the rest.
    fn record_response_chain(
        &mut self,
        request_id: &str,
        url: &str,
        kind: NetworkKind,
        resp: &veyra_net::HttpResponse,
        loader_id: &str,
        document_url: &str,
        started: bool,
        // M65: the request method + body (a JS `fetch()` POST
        // carries them; a subresource is GET / `None`).
        method: &str,
        request_body: Option<&[u8]>,
    ) {
        let body = self.store_body(resp.body.clone());
        self.records.push(NetworkRecord {
            request_id: request_id.to_string(),
            url: resp.final_url.clone(),
            kind,
            status: Some(resp.status),
            body,
            encoded_data_length: resp.body.len(),
            method: method.to_string(),
            request_body: request_body.map(|b| b.to_vec()),
            content_type: resp.header("content-type").map(|v| v.to_string()),
        });
        if started {
            self.emit_rest(
                request_id,
                loader_id,
                document_url,
                kind,
                &resp.final_url,
                &resp.redirects,
                resp.status,
                &resp.headers,
                &resp.content_type().unwrap_or_default(),
                resp.body.len(),
                &resp.version,
                resp.from_cache,
            );
        } else {
            self.emit_chain(
                request_id,
                loader_id,
                document_url,
                kind,
                url,
                &resp.final_url,
                &resp.redirects,
                resp.status,
                &resp.headers,
                &resp.content_type().unwrap_or_default(),
                resp.body.len(),
                &resp.version,
                resp.from_cache,
                method,
                request_body.map_or(0, |b| b.len()),
            );
        }
    }

    /// Record a failed subresource fetch. When the loader
    /// received an HTTP response (4xx/5xx, content-type
    /// rejection, over-cap body) the chain is emitted from that
    /// response — an honest `responseReceived` + `loadingFinished`
    /// for a resource the loader refused to USE. Otherwise
    /// (`None`) it is `loadingFailed` with the mapped
    /// `net::ERR_*` text (`net_err`), or `ERR_FAILED` when even
    /// that is unknown (cap refusals, bad schemes). M50: a
    /// pre-minted `err.request_id` means the `requestWillBeSent`
    /// was already emitted — emit only the rest.
    pub fn record_failed_resource(
        &mut self,
        url: &str,
        kind: NetworkKind,
        err: &ResourceError,
        net_err: Option<&NetError>,
        loader_id: &str,
        document_url: &str,
    ) {
        if is_data_url(url) {
            return;
        }
        let (request_id, started) = match &err.request_id {
            Some(id) => (id.clone(), true),
            None => (next_request_id(), false),
        };
        match &err.http_response {
            Some(resp) => {
                self.record_response_chain(
                    &request_id,
                    url,
                    kind,
                    resp,
                    loader_id,
                    document_url,
                    started,
                    // M65: a failed subresource is always a GET
                    // with no body.
                    "GET",
                    None,
                );
            }
            None => {
                self.records.push(NetworkRecord {
                    request_id: request_id.clone(),
                    url: url.to_string(),
                    kind,
                    status: None,
                    body: None,
                    encoded_data_length: 0,
                    method: "GET".to_string(),
                    request_body: None,
                    content_type: None,
                });
                let error_text = net_err
                    .map(net_error_text)
                    .unwrap_or("net::ERR_FAILED");
                if started {
                    self.emit_failed_rest(&request_id, kind, error_text, url);
                } else {
                    self.emit_failed(
                        &request_id,
                        loader_id,
                        document_url,
                        kind,
                        url,
                        error_text,
                        "GET",
                        0,
                    );
                }
            }
        }
    }

    /// Record one hook-observed fetch (`fetch()` or a module
    /// import) from the shared sink. `data:` URLs are skipped.
    /// On success the full chain is emitted (with the hop list
    /// the loader recorded); on failure with a received response
    /// the response chain is emitted; on failure without one,
    /// `loadingFailed`.
    pub fn record_fetch(&mut self, rec: NetworkFetchRecord, loader_id: &str) {
        if is_data_url(&rec.url) {
            return;
        }
        let request_id = rec.request_id.clone();
        match rec.error_text {
            Some(error_text) => match rec.http_response {
                Some(resp) => {
                    self.record_response_chain(
                        &request_id,
                        &rec.url,
                        rec.kind,
                        &resp,
                        loader_id,
                        &rec.document_url,
                        // JS fetch() has no interception hook
                        // (M50: out of scope) — never pre-started.
                        false,
                        &rec.method,
                        rec.request_body.as_deref(),
                    );
                }
                None => {
                    self.records.push(NetworkRecord {
                        request_id: request_id.clone(),
                        url: rec.url.clone(),
                        kind: rec.kind,
                        status: None,
                        body: None,
                        encoded_data_length: 0,
                        method: rec.method.clone(),
                        request_body: rec.request_body.clone(),
                        content_type: None,
                    });
                    self.emit_failed(
                        &request_id,
                        loader_id,
                        &rec.document_url,
                        rec.kind,
                        &rec.url,
                        &error_text,
                        &rec.method,
                        rec.request_body.as_ref().map_or(0, |b| b.len()),
                    );
                }
            },
            None => {
                let status = rec.status.unwrap_or(0);
                let len = rec.body.as_ref().map(|b| b.len()).unwrap_or(0);
                let body = rec.body.map(|b| self.store_body(b)).unwrap_or(None);
                self.records.push(NetworkRecord {
                    request_id: request_id.clone(),
                    url: rec.final_url.clone(),
                    kind: rec.kind,
                    status: rec.status,
                    body,
                    encoded_data_length: len,
                    method: rec.method.clone(),
                    request_body: rec.request_body.clone(),
                    content_type: rec
                        .headers
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                        .map(|(_, v)| v.clone()),
                });
                self.emit_chain(
                    &request_id,
                    loader_id,
                    &rec.document_url,
                    rec.kind,
                    &rec.url,
                    &rec.final_url,
                    &rec.redirects,
                    status,
                    &rec.headers,
                    &rec.mime_type,
                    len,
                    &rec.version,
                    rec.from_cache,
                    &rec.method,
                    rec.request_body.as_ref().map_or(0, |b| b.len()),
                );
            }
        }
    }
}

/// `data:` URLs are not network fetches and are never emitted
/// (the driver skips them too).
fn is_data_url(url: &str) -> bool {
    url.trim_start().to_ascii_lowercase().starts_with("data:")
}

