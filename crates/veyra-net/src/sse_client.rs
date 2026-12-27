//! EventSource / Server-Sent Events client (M254) — one
//! background thread per connection, the WebSocket M82 shape.
//!
//! The fetch path cannot be reused: `fetch_async` collects the
//! whole body under a total timeout, the opposite of what SSE
//! needs. This module is a streaming path beside fetch: the
//! thread owns a current-thread tokio runtime + a
//! `HyperTransport`, follows redirects, and forwards body
//! frames as byte chunks over a bounded `std::sync::mpsc`
//! channel the engine polls on tick. No total timeout, no
//! collect, no cache.
//!
//! Reconnect lives HERE, on the connection thread (plan stop
//! clause): the thread sleeps the server `retry:` delay
//! (shared atomic the JS parser updates), re-sends
//! `Last-Event-ID` (shared mutex), and reconnects while the
//! page sits idle — the engine thread only polls. The JS
//! binding owns spec validation (status / content-type /
//! CORS) on `Opened` and closes via the shared control flags;
//! a permanent failure (204, non-200, wrong content-type,
//! CORS) is decided there and stops this thread through
//! `closed`. Transport drops and clean EOF are `Dropped`:
//! error + CONNECTING on the JS side, reconnect here.
//!
//! Backpressure: the inbound channel is bounded; a flooding
//! server that fills it aborts the connection (`overflow`
//! flag + drop) instead of growing memory or silently
//! dropping events (plan risk clause).
//!
//! Offline emulation (M250): the binding sets `offline`;
//! the thread aborts a live stream (Dropped) and holds
//! reconnects until it clears.

use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc as std_mpsc, Arc, Mutex,
};
use std::time::Duration;

use bytes::Bytes;
use http::Request;
use http_body_util::{BodyExt, Full};

use crate::client::{EgressPolicy, HyperTransport, Transport};
use crate::redirect::{is_redirect, parse_http_url, resolve_redirect};
use crate::RedirectHop;

/// Bounded inbound capacity (chunks). The engine drains every
/// tick (10 ms); 64 frames of headroom is generous without
/// letting a flooding server buffer unboundedly.
pub const SSE_CHANNEL_CAPACITY: usize = 64;
/// Default reconnect delay before any server `retry:` field
/// (spec leaves it to the UA; Chrome uses ~3 s).
pub const SSE_DEFAULT_RETRY_MS: u64 = 3000;
/// Server `retry:` values are clamped to this ceiling so a
/// hostile/huge value cannot park the thread forever; the
/// floor keeps a `retry: 0` flood from hot-looping connects.
pub const SSE_MIN_RETRY_MS: u64 = 10;
pub const SSE_MAX_RETRY_MS: u64 = 60_000;
const MAX_REDIRECTS: usize = 20;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Shared control between the JS binding and the thread.
#[derive(Debug)]
pub struct SseControl {
    /// Binding closed it (close(), permanent failure, realm
    /// teardown): thread exits, no reconnect, no more events.
    pub closed: AtomicBool,
    /// Offline emulation: abort live stream, hold reconnect.
    pub offline: AtomicBool,
    /// Inbound channel overflowed: connection aborted.
    pub overflow: AtomicBool,
    /// Current reconnect delay (server `retry:` updates it).
    pub retry_ms: AtomicU64,
    /// Last event ID (parser updates it; sent on reconnect).
    pub last_event_id: Mutex<String>,
}

impl SseControl {
    pub fn new() -> Arc<Self> {
        Arc::new(SseControl {
            closed: AtomicBool::new(false),
            offline: AtomicBool::new(false),
            overflow: AtomicBool::new(false),
            retry_ms: AtomicU64::new(SSE_DEFAULT_RETRY_MS),
            last_event_id: Mutex::new(String::new()),
        })
    }
    fn retry_delay(&self) -> Duration {
        Duration::from_millis(
            self.retry_ms
                .load(Ordering::SeqCst)
                .clamp(SSE_MIN_RETRY_MS, SSE_MAX_RETRY_MS),
        )
    }
}

/// One inbound message for the engine.
#[derive(Debug)]
pub enum SseInbound {
    /// Response head received (after redirects). The binding
    /// validates status/content-type/CORS; on permanent
    /// failure it sets `closed` and fires error + CLOSED.
    Opened {
        status: u16,
        headers: Vec<(String, String)>,
        final_url: String,
        hops: Vec<RedirectHop>,
    },
    /// One body frame's bytes (not line-aligned).
    Chunk(Vec<u8>),
    /// Transport drop / EOF / offline abort / overflow: the
    /// binding fires `error`, readyState CONNECTING; this
    /// thread reconnects after the retry delay (unless
    /// closed/offline).
    Dropped(String),
}

/// Spawn the connection thread. `url` is absolute http(s);
/// `origin` is the serialized document origin (sent as
/// `Origin`, CORS mode); `cookie` is the initial Cookie
/// header the binding decided to attach (same-origin or
/// withCredentials), reused on reconnect — jar re-evaluation
/// per reconnect is a recorded Tier-1 remainder.
pub fn spawn_sse(
    url: &str,
    origin: Option<String>,
    cookie: Option<String>,
    control: Arc<SseControl>,
) -> std_mpsc::Receiver<SseInbound> {
    let (tx, rx) = std_mpsc::sync_channel::<SseInbound>(SSE_CHANNEL_CAPACITY);
    let url = url.to_string();
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(_) => {
                let _ = tx.send(SseInbound::Dropped(
                    "could not build a tokio runtime".to_string(),
                ));
                return;
            }
        };
        rt.block_on(run_sse(url, origin, cookie, control, tx));
    });
    rx
}

enum SendOutcome {
    Sent,
    /// Receiver gone (realm teardown): exit thread.
    Gone,
    /// Channel full: abort connection, report overflow.
    Overflow,
}

fn try_send(tx: &std_mpsc::SyncSender<SseInbound>, msg: SseInbound) -> SendOutcome {
    match tx.try_send(msg) {
        Ok(()) => SendOutcome::Sent,
        Err(std_mpsc::TrySendError::Disconnected(_)) => SendOutcome::Gone,
        Err(std_mpsc::TrySendError::Full(_)) => SendOutcome::Overflow,
    }
}

/// Sleep in small slices so close()/offline are honored
/// promptly. Returns false when closed (exit thread).
async fn wait_retry(control: &SseControl) -> bool {
    let mut remaining = control.retry_delay();
    loop {
        if control.closed.load(Ordering::SeqCst) {
            return false;
        }
        if remaining.is_zero() && !control.offline.load(Ordering::SeqCst) {
            return true;
        }
        let slice = remaining.min(Duration::from_millis(25));
        tokio::time::sleep(if slice.is_zero() {
            Duration::from_millis(25)
        } else {
            slice
        })
        .await;
        remaining = remaining.saturating_sub(slice);
    }
}

async fn run_sse(
    url: String,
    origin: Option<String>,
    cookie: Option<String>,
    control: Arc<SseControl>,
    tx: std_mpsc::SyncSender<SseInbound>,
) {
    let transport = HyperTransport::new(CONNECT_TIMEOUT);
    let mut first = true;
    loop {
        if control.closed.load(Ordering::SeqCst) {
            return;
        }
        if !first {
            if !wait_retry(&control).await {
                return;
            }
        }
        first = false;
        // Offline from the start: hold without an error
        // storm — one Dropped so the binding shows
        // CONNECTING + error, then wait for online.
        if control.offline.load(Ordering::SeqCst) {
            match try_send(&tx, SseInbound::Dropped("offline".to_string())) {
                SendOutcome::Gone => return,
                _ => {}
            }
            if !wait_retry(&control).await {
                return;
            }
        }
        match connect_and_stream(&transport, &url, &origin, &cookie, &control, &tx).await {
            Flow::Exit => return,
            Flow::Reconnect => continue,
        }
    }
}

enum Flow {
    Exit,
    Reconnect,
}

async fn connect_and_stream(
    transport: &HyperTransport,
    url: &str,
    origin: &Option<String>,
    cookie: &Option<String>,
    control: &SseControl,
    tx: &std_mpsc::SyncSender<SseInbound>,
) -> Flow {
    let mut current = match parse_http_url(url) {
        Ok(u) => u,
        Err(e) => {
            // Binding validated the scheme; a parse failure
            // here is permanent — report and stop via closed
            // semantics on the binding side is impossible
            // (Dropped reconnects), so exit after reporting.
            let _ = try_send(tx, SseInbound::Dropped(format!("bad URL: {e:?}")));
            return Flow::Exit;
        }
    };
    let mut hops: Vec<RedirectHop> = Vec::new();
    let resp = loop {
        if control.closed.load(Ordering::SeqCst) {
            return Flow::Exit;
        }
        let last_id = control
            .last_event_id
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let mut builder = Request::builder()
            .method("GET")
            .uri(current.to_display())
            .header("user-agent", veyra_core::VEYRA_USER_AGENT)
            .header("accept", "text/event-stream")
            .header("cache-control", "no-cache");
        if let Some(origin) = origin {
            builder = builder.header("origin", origin.as_str());
        }
        if let Some(cookie) = cookie {
            builder = builder.header("cookie", cookie.as_str());
        }
        if !last_id.is_empty() {
            builder = builder.header("last-event-id", last_id.as_str());
        }
        let req = match builder.body(Full::new(Bytes::new())) {
            Ok(r) => r,
            Err(e) => {
                let _ = try_send(tx, SseInbound::Dropped(format!("bad request: {e}")));
                return Flow::Reconnect;
            }
        };
        // PNA: the binding already refused literal
        // more-private targets synchronously (WS shape);
        // the transport resolver backstop uses Loopback
        // (unrestricted) like navigation. Hostname
        // rebinding pinning is a recorded remainder.
        let policy = EgressPolicy::default();
        let send = transport.send(req, &policy);
        let resp = tokio::select! {
            r = tokio::time::timeout(CONNECT_TIMEOUT, send) => match r {
                Ok(Ok(resp)) => resp,
                Ok(Err(e)) => {
                    return dropped(tx, format!("connect failed: {e:?}"));
                }
                Err(_) => {
                    return dropped(tx, "connect timed out".to_string());
                }
            },
            _ = flag_watch(control) => {
                if control.closed.load(Ordering::SeqCst) {
                    return Flow::Exit;
                }
                return dropped(tx, "offline".to_string());
            }
        };
        let status = resp.status().as_u16();
        let headers: Vec<(String, String)> = resp
            .headers()
            .iter()
            .map(|(k, v)| {
                (
                    k.as_str().to_string(),
                    String::from_utf8_lossy(v.as_bytes()).into_owned(),
                )
            })
            .collect();
        let location = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("location"))
            .map(|(_, v)| v.clone());
        if is_redirect(status, location.as_deref()) {
            if hops.len() >= MAX_REDIRECTS {
                return dropped(tx, "too many redirects".to_string());
            }
            let loc = location.clone().unwrap_or_default();
            let next = match resolve_redirect(&current, &loc, hops.len(), MAX_REDIRECTS) {
                Ok(n) => n,
                Err(e) => return dropped(tx, format!("bad redirect: {e:?}")),
            };
            hops.push(RedirectHop {
                url: current.to_display(),
                status,
                location,
                headers,
                version: String::new(),
            });
            current = next;
            continue;
        }
        break (status, headers, resp);
    };
    let (status, headers, mut resp) = resp;
    match try_send(
        tx,
        SseInbound::Opened {
            status,
            headers,
            final_url: current.to_display(),
            hops,
        },
    ) {
        SendOutcome::Sent => {}
        SendOutcome::Gone => return Flow::Exit,
        SendOutcome::Overflow => {
            control.overflow.store(true, Ordering::SeqCst);
            return dropped(tx, "inbound overflow".to_string());
        }
    }
    // Stream frames until EOF/error/close/offline. The
    // select tick is what makes close()/offline prompt on an
    // idle stream with no frames arriving.
    loop {
        if control.closed.load(Ordering::SeqCst) {
            return Flow::Exit;
        }
        if control.offline.load(Ordering::SeqCst) {
            return dropped(tx, "offline".to_string());
        }
        let frame = tokio::select! {
            f = resp.body_mut().frame() => f,
            _ = tokio::time::sleep(Duration::from_millis(100)) => continue,
        };
        match frame {
            None => return dropped(tx, "connection closed by server".to_string()),
            Some(Err(e)) => return dropped(tx, format!("stream error: {e}")),
            Some(Ok(frame)) => {
                if let Ok(data) = frame.into_data() {
                    if data.is_empty() {
                        continue;
                    }
                    match try_send(tx, SseInbound::Chunk(data.to_vec())) {
                        SendOutcome::Sent => {}
                        SendOutcome::Gone => return Flow::Exit,
                        SendOutcome::Overflow => {
                            control.overflow.store(true, Ordering::SeqCst);
                            // Channel is full; the Dropped
                            // itself may not fit — the binding
                            // also polls the overflow flag.
                            let _ = try_send(
                                tx,
                                SseInbound::Dropped("inbound overflow".to_string()),
                            );
                            return Flow::Reconnect;
                        }
                    }
                }
                // Trailers ignored.
            }
        }
    }
}

fn dropped(tx: &std_mpsc::SyncSender<SseInbound>, msg: String) -> Flow {
    match try_send(tx, SseInbound::Dropped(msg)) {
        SendOutcome::Gone => Flow::Exit,
        _ => Flow::Reconnect,
    }
}

/// Resolves when closed or offline flips on (polled; the
/// flags are plain atomics shared with the binding).
async fn flag_watch(control: &SseControl) {
    loop {
        if control.closed.load(Ordering::SeqCst)
            || control.offline.load(Ordering::SeqCst)
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}
