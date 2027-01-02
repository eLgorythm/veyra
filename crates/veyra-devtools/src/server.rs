//! The DevTools server (M21): HTTP + WebSocket plumbing, session
//! routing, CDP dispatch.
//!
//! Transport (ENGINE_DECISIONS §7): `tokio-tungstenite` for the
//! WebSocket, plain HTTP/1.1 on `tokio` for `GET /json/version`
//! and `GET /json/list`. The HTTP surface is two GET endpoints,
//! so it is a small hand-rolled responder — no `reqwest`, no
//! `hyper` server — and the WebSocket handshake itself is done
//! by tungstenite (`create_response` + `from_raw_socket`), not
//! by hand-rolled header math. One `TcpListener` serves both:
//! the request head decides whether a connection is an HTTP GET
//! or a WebSocket upgrade.
//!
//! Security: the listener binds `127.0.0.1` ONLY (asserted in a
//! test via `local_addr().ip().is_loopback()`), and the server
//! only exists when the user runs `veyra devtools` — opt-in,
//! off by default, no listener otherwise. M201/M202 H12: the
//! browser WS path carries a per-process random token
//! (`/devtools/browser/browser-{token}`, announced in
//! `/json/version`'s `webSocketDebuggerUrl` and the CLI
//! output) and page WS URLs carry `?token=`; a WS upgrade
//! without/with a wrong token is refused 403. `/json/*`
//! stays unauthenticated discovery (Chrome's model) because
//! Playwright `connectOverCDP(http://127.0.0.1:{port})` /
//! Puppeteer fetch it before they know any token — so a
//! local process that can fetch `/json/version` can learn
//! the token; the token stops guessing and drive-by pages
//! (with the Host/Origin loopback check), not a local
//! process with loopback HTTP access. Recorded residual.
//!
//! Threading: the `Engine` lives on the engine thread (see
//! `actor.rs`) and never moves. Connection tasks on the tokio
//! runtime talk to it only through `EngineActor` commands.

use std::collections::{HashMap, HashSet};
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{
    stream::{SplitSink, SplitStream},
    SinkExt, StreamExt,
};
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, watch};
use tokio_tungstenite::tungstenite::handshake::server::create_response;
use tokio_tungstenite::tungstenite::http::{Request as HttpRequest, StatusCode as HttpStatus};
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::{tungstenite::Message, WebSocketStream};

use crate::actor::{
    Consumer, EngineActor, PauseDecision, PauseMatcher, PauseQuery, PauseSide, TargetEvent,
};
use crate::protocol::*;
use veyra_engine_api::{
    decode_base64, encode_base64, url_pattern_matches, CallArgument, ClipRect, ColorScheme,
    ConsoleEntry, CookieInput, CookieView, InterceptDecision, InterceptPhase, JsError, JsObjectId,
    JsValue, KeyEventKind, MouseEventKind, ReducedMotion, TouchEventKind, TouchPointInput,
    Engine, InitScriptOwner,
};

/// M204 H16: broadcast capacity for target events. A single
/// navigation burst (network triplets per subresource, frame
/// lifecycle, console/exception drains) can pass 64 events
/// while a connection is busy awaiting a command; the old
/// cap dropped the overflow silently and the client hung
/// waiting for an event that would never come. 1024 covers
/// realistic bursts; a receiver that still lags is
/// disconnected in a controlled way (logged) instead of
/// silently desyncing — see `Connection::note_lagged`.
const EVENT_BROADCAST_CAP: usize = 1024;

/// Errors starting the server (bind failure, mostly).
#[derive(Debug)]
pub enum ServerError {
    Io(io::Error),
}

impl std::fmt::Display for ServerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServerError::Io(e) => write!(f, "DevTools server failed to start: {e}"),
        }
    }
}

impl std::error::Error for ServerError {}

impl From<io::Error> for ServerError {
    fn from(e: io::Error) -> Self {
        ServerError::Io(e)
    }
}

static NEXT_SERVER_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_CONTEXT_ID: AtomicU32 = AtomicU32::new(1);

/// M202 H12: execution-context ids from a random per-process
/// seed (u32 space; clients only echo them back).
fn next_context_id() -> u32 {
    static SEED: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    let seed = *SEED.get_or_init(|| (veyra_core::random_u64() as u32) | (1 << 30));
    seed.wrapping_add(NEXT_CONTEXT_ID.fetch_add(1, Ordering::Relaxed))
}

/// M127: the real-time bound for CDP `Runtime.evaluate` /
/// `Runtime.callFunctionOn` with `awaitPromise: true` — the
/// server waits (sleep-sliced tick pumping in `drive_await`)
/// up to this long for the promise to settle. 30 s matches
/// BiDi's `BIDI_AWAIT_WAIT` (M105) and Playwright's default
/// 30 s evaluate timeout, so the client may time out first —
/// that is the client's own timeout, not a server failure.
/// Before M127 CDP passed `None` here (the fast-error path:
/// "promise did not settle after draining jobs" with no
/// real-time waiting), which Playwright rewrote as
/// "Execution context was destroyed" for any Promise still
/// pending right after `goto` (G2). Non-awaited evaluates
/// never reach `drive_await` and are untouched.
const CDP_AWAIT_WAIT: Duration = Duration::from_secs(30);

/// Shared server state: the engine actor, the target-event
/// broadcast, the shutdown channel, and the per-target loader ids
/// (last navigation's loader id, for `Page.getFrameTree`).
pub struct ServerState {
    pub actor: EngineActor,
    pub events: broadcast::Sender<TargetEvent>,
    pub shutdown_tx: watch::Sender<bool>,
    pub browser_id: String,
    /// M201 H12: token required on /devtools/page/ URLs.
    pub page_token: String,
    pub port: u16,
    pub start: Instant,
    pub loader_ids: Mutex<HashMap<u64, String>>,
    /// M146: per-target count of CDP sessions with
    /// `Fetch.enable { handleAuthRequests: true }` (one count
    /// per session enable on any connection). The
    /// `AuthPaused` arm consults it — NOT the per-connection
    /// session list — because the pause is broadcast to EVERY
    /// connection and a per-connection fail-open would race
    /// the answering session on another connection (check-2
    /// bug: Playwright's connection auto-continued while the
    /// raw connection waited for the client's answer).
    /// Written synchronously on enable/disable/detach/
    /// disconnect/target-destroy, mirroring the actor's
    /// `interception_enabled` refcount.
    pub auth_enabled: Mutex<HashMap<u64, usize>>,
    /// `Emulation.setTimezoneOverride` per target (M147): the
    /// zone NAME, last write wins — a plain value map, NOT a
    /// refcount (an override is state, not a session count).
    /// Mirrors the engine's per-tab `TabJs.timezone_override`;
    /// cleared when the target dies. A poisoned lock recovers
    /// via `into_inner`, like `set_auth_enabled`.
    pub timezone_overrides: Mutex<HashMap<u64, String>>,
}


/// M220 A200-M20: map an engine navigation failure message to
/// Chrome's `net::ERR_*` errorText vocabulary.
fn navigate_error_text(message: &str) -> String {
    if let Some(pos) = message.find("net::ERR_") {
        let rest = &message[pos..];
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == ':' || c == '_'))
            .unwrap_or(rest.len());
        return rest[..end].to_string();
    }
    let lower = message.to_ascii_lowercase();
    let name = if lower.contains("refused") {
        "net::ERR_CONNECTION_REFUSED"
    } else if lower.contains("reset") {
        "net::ERR_CONNECTION_RESET"
    } else if lower.contains("timed out") || lower.contains("timeout") {
        "net::ERR_TIMED_OUT"
    } else if lower.contains("dns") || lower.contains("name") && lower.contains("resolv") {
        "net::ERR_NAME_NOT_RESOLVED"
    } else if lower.contains("too many redirects") {
        "net::ERR_TOO_MANY_REDIRECTS"
    } else if lower.contains("unsupported url scheme")
        || lower.contains("unsupported scheme")
    {
        "net::ERR_UNKNOWN_URL_SCHEME"
    } else if lower.contains("invalid url") {
        "net::ERR_INVALID_URL"
    } else if lower.contains("blocked") {
        "net::ERR_BLOCKED_BY_CLIENT"
    } else if lower.contains("cert") || lower.contains("tls") {
        "net::ERR_CERT_AUTHORITY_INVALID"
    } else {
        "net::ERR_FAILED"
    };
    name.to_string()
}

impl ServerState {
    pub fn browser_ws_url(&self) -> String {
        format!(
            "ws://127.0.0.1:{}/devtools/browser/{}",
            self.port, self.browser_id
        )
    }

    pub fn page_ws_url(&self, target_id: u64) -> String {
        format!(
            "ws://127.0.0.1:{}/devtools/page/{}?token={}",
            self.port, target_id, self.page_token
        )
    }

    /// Mark a target as auth-armed (M146). Refcounted, mirroring
    /// `EngineActor::set_interception_enabled`: each
    /// `Fetch.enable { handleAuthRequests: true }` on any
    /// connection adds one, each matching disable / detach /
    /// disconnect / target-destroy removes one. A poisoned lock
    /// recovers via `into_inner` instead of panicking.
    pub fn set_auth_enabled(&self, target_id: u64, enabled: bool) {
        let mut map = self
            .auth_enabled
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if enabled {
            *map.entry(target_id).or_insert(0) += 1;
        } else if let Some(n) = map.get_mut(&target_id) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                map.remove(&target_id);
            }
        }
    }

    /// Whether any CDP session has auth armed for this target
    /// (M146). Read by the `AuthPaused` arm.
    pub fn is_auth_enabled(&self, target_id: u64) -> bool {
        self.auth_enabled
            .lock()
            .map(|m| m.contains_key(&target_id))
            .unwrap_or(false)
    }

    /// Record / clear a target's timezone override (M147).
    /// `Some(name)` stores the zone, `None` removes it
    /// (clear, or target destroy). Last write wins.
    pub fn set_timezone_override(&self, target_id: u64, timezone: Option<String>) {
        let mut map = self
            .timezone_overrides
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match timezone {
            Some(name) => {
                map.insert(target_id, name);
            }
            None => {
                map.remove(&target_id);
            }
        }
    }

    /// The zone NAME a target's `Date` is overridden to
    /// (M147), if any. Currently read by nothing but tests —
    /// the engine holds the authoritative per-tab value; this
    /// map is the server's record of what was set.
    pub fn timezone_override(&self, target_id: u64) -> Option<String> {
        self.timezone_overrides
            .lock()
            .map(|m| m.get(&target_id).cloned())
            .unwrap_or(None)
    }

    /// CDP timestamp: UTC seconds since the Unix epoch (what
    /// Chrome puts in `loadEventFired` / `lifecycleEvent` /
    /// `consoleAPICalled`). Not a monotonic clock — the values
    /// are wall-clock time, so clients that compare them with
    /// `Date.now()` see consistent numbers.
    pub fn epoch_now(&self) -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0)
    }

    /// The frame id for a target: the target id itself. Chrome's
    /// invariant, matched here: a page target's MAIN frame id
    /// equals its target id (subframes get their own ids, but
    /// Veyra has no separate frame documents — one frame per
    /// target, always the main frame). Playwright keys its frame
    /// sessions by target id and looks them up by frame id, so
    /// any other scheme ("frame-{id}") makes its
    /// `_sessionForFrame` miss and report "Frame has been
    /// detached." Stable across navigations of the same target.
    pub fn frame_id(target_id: u64) -> String {
        target_id.to_string()
    }

    pub fn loader_id_for(&self, target_id: u64) -> String {
        self.loader_ids
            .lock()
            .expect("loader_ids lock is not poisoned")
            .get(&target_id)
            .cloned()
            .unwrap_or_else(|| format!("loader-{target_id}"))
    }

    pub fn set_loader_id(&self, target_id: u64, loader_id: String) {
        self.loader_ids
            .lock()
            .expect("loader_ids lock is not poisoned")
            .insert(target_id, loader_id);
    }
}

/// A running DevTools server. Owns the listener thread; dropping
/// it (or `shutdown()`) stops the listener, closes every WS
/// connection, drops the engine and joins both threads.
pub struct DevToolsServer {
    port: u16,
    /// The listener's bound address (`127.0.0.1:{port}`) —
    /// the loopback-only proof the tests assert on.
    local_addr: SocketAddr,
    browser_id: String,
    shutdown_tx: watch::Sender<bool>,
    server_thread: Option<std::thread::JoinHandle<()>>,
}

/// The pieces a shared (combined-protocol) start creates that
/// the second server needs (M122): the actor, the engine thread
/// handle, and the shutdown channel. `start` keeps its own contract
/// — it creates its own channels and engine and returns only the
/// server; `start_shared` returns the pieces so the caller can
/// hand them to the second server instead of starting a second
/// engine. The broadcast channel is NOT returned: the actor
/// already carries its Sender (its `events()` is the subscribe
/// side both servers use), so there is nothing for the second
/// server to take. The caller owns `engine_thread` and must join it
/// exactly once, after both servers have drained (their states
/// hold the last actor clones — the engine thread exits when
/// the last clone drops).
pub struct SharedStart {
    pub server: DevToolsServer,
    pub actor: EngineActor,
    pub engine_thread: std::thread::JoinHandle<()>,
    pub shutdown_tx: watch::Sender<bool>,
}

impl DevToolsServer {
    /// Bind `127.0.0.1:{port}` (`port = 0` picks an ephemeral
    /// port), spawn the engine thread and the server thread, and
    /// return. The engine starts with ONE blank page
    /// (`about:blank`, tab 1).
    pub fn start(port: u16) -> Result<Self, ServerError> {
        let std_listener = std::net::TcpListener::bind(("127.0.0.1", port))?;
        std_listener.set_nonblocking(true)?;
        let local: SocketAddr = std_listener.local_addr()?;
        debug_assert!(
            local.ip().is_loopback(),
            "DevTools must bind loopback only"
        );
        let port = local.port();
        let browser_id = format!("browser-{}", veyra_core::random_token());
        let ws_url = format!("ws://127.0.0.1:{port}/devtools/browser/{browser_id}");
        let (events_tx, _) = broadcast::channel::<TargetEvent>(EVENT_BROADCAST_CAP);
        let (shutdown_tx, _) = watch::channel(false);
        let (actor, engine_thread) = EngineActor::start(ws_url, events_tx.clone());
        let state = Arc::new(ServerState {
            actor,
            events: events_tx,
            shutdown_tx: shutdown_tx.clone(),
            browser_id: browser_id.clone(),
            page_token: veyra_core::random_token(),
            port,
            start: Instant::now(),
            loader_ids: Mutex::new(HashMap::new()),
            auth_enabled: Mutex::new(HashMap::new()),
            timezone_overrides: Mutex::new(HashMap::new()),
        });
        let listener = std_listener;
        let server_thread =
            std::thread::spawn(move || serve(listener, state, Some(engine_thread)));
        Ok(DevToolsServer {
            port,
            local_addr: local,
            browser_id,
            shutdown_tx,
            server_thread: Some(server_thread),
        })
    }

    /// Like `start`, but the shared half of a combined
    /// CDP+BiDi server (M122): the engine and the shutdown
    /// channel are created here and returned in `SharedStart`
    /// so the caller can hand them to the BiDi server instead
    /// of starting a second engine. (The broadcast channel is
    /// also created here — `EngineActor::start` needs it — but
    /// is not returned: the actor carries its Sender.)
    /// The `browser_ws_url` the actor carries is the CDP one:
    /// it has exactly one consumer, `/json/version`'s
    /// `webSocketDebuggerUrl` — a BiDi root URL there would be
    /// wrong. The server thread is spawned with NO engine
    /// handle (`serve` gets `None`): the caller owns the single
    /// engine thread and joins it exactly once.
    pub fn start_shared(port: u16) -> Result<SharedStart, ServerError> {
        let std_listener = std::net::TcpListener::bind(("127.0.0.1", port))?;
        std_listener.set_nonblocking(true)?;
        let local: SocketAddr = std_listener.local_addr()?;
        debug_assert!(
            local.ip().is_loopback(),
            "DevTools must bind loopback only"
        );
        let port = local.port();
        let browser_id = format!("browser-{}", veyra_core::random_token());
        let ws_url = format!("ws://127.0.0.1:{port}/devtools/browser/{browser_id}");
        let (events_tx, _) = broadcast::channel::<TargetEvent>(EVENT_BROADCAST_CAP);
        let (shutdown_tx, _) = watch::channel(false);
        let (actor, engine_thread) = EngineActor::start(ws_url, events_tx.clone());
        let state = Arc::new(ServerState {
            actor: actor.clone(),
            events: events_tx.clone(),
            shutdown_tx: shutdown_tx.clone(),
            browser_id: browser_id.clone(),
            page_token: veyra_core::random_token(),
            port,
            start: Instant::now(),
            loader_ids: Mutex::new(HashMap::new()),
            auth_enabled: Mutex::new(HashMap::new()),
            timezone_overrides: Mutex::new(HashMap::new()),
        });
        let listener = std_listener;
        let server_thread = std::thread::spawn(move || serve(listener, state, None));
        Ok(SharedStart {
            server: DevToolsServer {
                port,
                local_addr: local,
                browser_id,
                shutdown_tx: shutdown_tx.clone(),
                server_thread: Some(server_thread),
            },
            actor,
            engine_thread,
            shutdown_tx,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// The listener's bound socket address. The loopback-only
    /// guarantee is asserted on this in tests:
    /// `local_addr().ip().is_loopback()`.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn browser_id(&self) -> &str {
        &self.browser_id
    }

    pub fn browser_ws_url(&self) -> String {
        format!(
            "ws://127.0.0.1:{}/devtools/browser/{}",
            self.port, self.browser_id
        )
    }

    pub fn version_url(&self) -> String {
        format!("http://127.0.0.1:{}/json/version", self.port)
    }

    pub fn list_url(&self) -> String {
        format!("http://127.0.0.1:{}/json/list", self.port)
    }

    /// Graceful shutdown: stop the listener, close every WS
    /// connection, drop the engine, join both threads. Idempotent.
    ///
    /// `send_replace` (not `send`): `send` DROPS the value when
    /// no receiver exists yet — and `serve_async` subscribes on
    /// the server thread, so a fast `shutdown()` right after
    /// `start()` would lose the signal and the server would run
    /// forever. `send_replace` stores the value unconditionally,
    /// so a later subscriber still reads `true`.
    pub fn shutdown(&mut self) {
        self.shutdown_tx.send_replace(true);
        if let Some(handle) = self.server_thread.take() {
            let _ = handle.join();
        }
    }

    /// Block until the server exits on its own (Ctrl-C or
    /// `Browser.close`). Like `shutdown`, but without signalling.
    pub fn wait(&mut self) {
        if let Some(handle) = self.server_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for DevToolsServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// The server thread: a current-thread tokio runtime serving the
/// listener until shutdown, then draining connections and joining
/// the engine thread — unless `engine_thread` is `None`
/// (combined mode, M122: the combined handle owns the single
/// engine thread and joins it exactly once). The engine thread
/// exits when the last `EngineActor` clone drops — that happens
/// when this function drops `state` after the drain.
fn serve(
    std_listener: std::net::TcpListener,
    state: Arc<ServerState>,
    engine_thread: Option<std::thread::JoinHandle<()>>,
) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("DevTools tokio runtime builds");
    rt.block_on(serve_async(std_listener, state.clone()));
    drop(state);
    if let Some(handle) = engine_thread {
        let _ = handle.join();
    }
}

async fn serve_async(std_listener: std::net::TcpListener, state: Arc<ServerState>) {
    // `from_std` registers the socket with the reactor, so it must
    // run inside the runtime (calling it in `start()` panics with
    // "there is no reactor running").
    let listener =
        TcpListener::from_std(std_listener).expect("bound listener converts inside the runtime");
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    let mut conns = tokio::task::JoinSet::new();
    // Created once and pinned: a fresh `ctrl_c()` future each
    // loop iteration could miss a SIGINT that arrives between
    // iterations.
    let mut ctrl_c = Box::pin(tokio::signal::ctrl_c());
    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            _ = &mut ctrl_c => {
                // `send_replace`: same lost-signal reason as in
                // `shutdown` — store unconditionally.
                state.shutdown_tx.send_replace(true);
                break;
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        let s = state.clone();
                        conns.spawn(async move {
                            handle_stream(stream, s).await;
                        });
                    }
                    Err(_) => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                    }
                }
            }
            Some(_) = conns.join_next() => {}
        }
    }
    drop(listener);
    while conns.join_next().await.is_some() {}
}

/// One TCP connection: read the request head, then route to plain
/// HTTP or to a WebSocket upgrade.
async fn handle_stream(stream: TcpStream, state: Arc<ServerState>) {
    let _ = stream.set_nodelay(true); // M91: Nagle/delayed-ACK on the CDP WebSocket (M90 §5).
    let mut stream = stream;
    let mut head: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk).await {
            Ok(0) => return, // Client closed before sending anything.
            Ok(n) => {
                head.extend_from_slice(&chunk[..n]);
                if head.len() > 16 * 1024 {
                    return; // Absurd head; close.
                }
                if find_subslice(&head, b"\r\n\r\n").is_some() {
                    break;
                }
            }
            Err(_) => return,
        }
    }
    let head_end = find_subslice(&head, b"\r\n\r\n").unwrap() + 4;
    let head_text = String::from_utf8_lossy(&head[..head_end]).into_owned();
    let leftover = head[head_end..].to_vec();
    let mut lines = head_text.lines();
    let request_line = match lines.next() {
        Some(l) => l,
        None => return,
    };
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((
                name.trim().to_ascii_lowercase(),
                value.trim().to_string(),
            ))
        })
        .collect();
    // M201 H12: Host/Origin loopback check before routing
    // (HTTP /json/* and WS upgrade alike).
    if !veyra_core::loopback_headers_ok(&headers) {
        respond_http_error(stream, 403, "forbidden host or origin").await;
        return;
    }
    let is_upgrade = headers.iter().any(|(name, value)| {
        name == "upgrade" && value.eq_ignore_ascii_case("websocket")
    });
    if is_upgrade && path.starts_with("/devtools/") {
        handle_websocket(stream, leftover, method, path, &headers, state).await;
    } else {
        handle_http(stream, method, path, state).await;
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The origin of a document URL (`scheme://host[:port]` for
/// http(s), empty for anything else such as `about:blank`).
/// Hand-parsed: the DevTools server takes no URL dependency for
/// this one string operation.
fn origin_of(url: &str) -> String {
    let Some(after_scheme) = url.split("://").nth(1) else {
        return String::new();
    };
    let host = after_scheme.split('/').next().unwrap_or("");
    if host.is_empty() {
        return String::new();
    }
    let scheme = url.split("://").next().unwrap_or("");
    format!("{scheme}://{host}")
}

/// Parse a `Fetch.continueRequest` / `fulfillRequest` `headers`
/// value (M50): CDP's array of `{name, value}` entries, or —
/// leniently — a plain object. `None` (absent) is no override.
fn parse_fetch_headers(
    value: Option<&Value>,
) -> Result<Option<Vec<(String, String)>>, (i64, String)> {
    let Some(value) = value else {
        return Ok(None);
    };
    match value {
        Value::Array(entries) => {
            let mut out = vec![];
            for entry in entries {
                let name = entry
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "header entries need a name".to_string()))?;
                let val = entry
                    .get("value")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "header entries need a value".to_string()))?;
                out.push((name.to_string(), val.to_string()));
            }
            Ok(Some(out))
        }
        Value::Object(map) => Ok(Some(
            map.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect(),
        )),
        _ => Err((
            INVALID_PARAMS,
            "headers must be an array or object".to_string(),
        )),
    }
}

/// Parse + validate the `clip` parameter of `Page.captureScreenshot`
/// (M26). Returns `Ok(None)` when the request carries no clip, or
/// an explicit JSON `null` (null = absent, as in serde's `Option`
/// reading). The returned rect is integer pixels: the enclosing
/// integer rect of the float clip (floor origin, ceil far edge —
/// the same rule as Playwright's `enclosingIntSize`).
///
/// All errors are `INVALID_PARAMS`, validated BEFORE any rendering:
/// clip is not an object; `x`/`y`/`width`/`height` missing or not
/// numbers; any of them NaN/infinite; `width`/`height` <= 0;
/// `scale` present and not exactly 1 (Veyra rasterizes at 1x and
/// has no resampling — the same honest refusal as
/// `Emulation.setDeviceMetricsOverride` for dsf != 1). A clip
/// whose visible part is empty (entirely off the negative side)
/// is also rejected here; the positive side is caught by the
/// engine's viewport intersection, same error code.
fn parse_clip(params: &Value) -> Result<Option<ClipRect>, (i64, String)> {
    let Some(clip) = params.get("clip") else {
        return Ok(None);
    };
    if clip.is_null() {
        return Ok(None);
    }
    let obj = clip
        .as_object()
        .ok_or((INVALID_PARAMS, "clip must be an object".to_string()))?;
    let field = |name: &str| -> Result<f64, (i64, String)> {
        obj.get(name).and_then(Value::as_f64).ok_or((
            INVALID_PARAMS,
            format!("clip.{name} is required and must be a number"),
        ))
    };
    let (x, y, w, h) = (field("x")?, field("y")?, field("width")?, field("height")?);
    for (name, v) in [("x", x), ("y", y), ("width", w), ("height", h)] {
        if !v.is_finite() {
            return Err((INVALID_PARAMS, format!("clip.{name} must be finite")));
        }
    }
    if w <= 0.0 || h <= 0.0 {
        return Err((
            INVALID_PARAMS,
            "clip width and height must be positive".to_string(),
        ));
    }
    if let Some(scale) = obj.get("scale").and_then(Value::as_f64) {
        if !scale.is_finite() || scale <= 0.0 {
            return Err((
                INVALID_PARAMS,
                "clip scale must be a positive number".to_string(),
            ));
        }
        if scale != 1.0 {
            return Err((
                INVALID_PARAMS,
                "clip scale != 1 is not supported".to_string(),
            ));
        }
    }
    // Enclosing integer rect: floor the origin, ceil the far edge.
    let ix = x.floor();
    let iy = y.floor();
    let mut iw = (x + w).ceil() - ix;
    let mut ih = (y + h).ceil() - iy;
    // A negative origin is legal (partial overlap): shift the
    // origin to 0 and shrink the extent by the same amount.
    let ix = if ix < 0.0 {
        iw += ix;
        0.0
    } else {
        ix
    };
    let iy = if iy < 0.0 {
        ih += iy;
        0.0
    } else {
        iy
    };
    if iw <= 0.0 || ih <= 0.0 {
        return Err((INVALID_PARAMS, "clip is outside the viewport".to_string()));
    }
    Ok(Some(ClipRect {
        x: ix as u32,
        y: iy as u32,
        width: iw as u32,
        height: ih as u32,
    }))
}

/// Serialize one stored cookie as a CDP `Network.Cookie` (M42).
/// Chrome's convention, which the Playwright driver relies on
/// (`filterCookies` / `domainMatches`): a domain cookie's
/// `domain` carries a LEADING DOT, a host-only cookie's does not;
/// `expires` is `-1` for a session cookie, else epoch seconds;
/// `size` is the byte length of `name + value`; `sameSite` is
/// normalized to `Strict` / `Lax` / `None`, and absent becomes
/// `"Lax"` (the driver's own fallback — `sameSite ?? "Lax"`).
fn cdp_cookie_json(view: &CookieView) -> Value {
    let domain = match (&view.domain, view.host_only) {
        (Some(d), false) => format!(".{d}"),
        (Some(d), true) => d.clone(),
        (None, _) => String::new(),
    };
    let expires = match view.expires {
        Some(t) => t
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(-1),
        None => -1,
    };
    let same_site = match view.same_site.as_deref() {
        Some(s) if s.eq_ignore_ascii_case("strict") => "Strict",
        Some(s) if s.eq_ignore_ascii_case("none") => "None",
        _ => "Lax",
    };
    json!({
        "name": view.name,
        "value": view.value,
        "domain": domain,
        "path": view.path,
        "expires": expires,
        "size": view.name.len() + view.value.len(),
        "httpOnly": view.http_only,
        "secure": view.secure,
        "session": view.expires.is_none(),
        "sameSite": same_site,
    })
}

/// Validate `Storage.setCookies` params into jar inputs (M42).
/// ATOMIC: one invalid cookie fails the whole call with
/// `-32602` and nothing is set. The rules are the Playwright
/// driver's `rewriteCookies` contract: a cookie has EITHER
/// `url` OR (`domain` AND `path`); with `url` the domain is
/// the URL hostname (host-only), the path is the default path,
/// `secure` is (https:); with `domain` the cookie is a domain
/// cookie with path default `"/"`. `expires` absent / `-1` =
/// session, `0` = delete (the jar honours it), positive =
/// epoch seconds. `sameSite` must be `Strict` / `Lax` / `None`
/// when present (case-insensitive). `partitionKey` is an
/// honest error (no partitioned cookies in Veyra).
fn parse_cdp_set_cookies(params: &Value) -> Result<Vec<CookieInput>, (i64, String)> {
    let cookies = params
        .get("cookies")
        .and_then(Value::as_array)
        .ok_or((INVALID_PARAMS, "cookies must be an array".to_string()))?;
    let mut out = Vec::with_capacity(cookies.len());
    for cookie in cookies {
        let obj = cookie
            .as_object()
            .ok_or((INVALID_PARAMS, "each cookie must be an object".to_string()))?;
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .ok_or((INVALID_PARAMS, "cookie name is required".to_string()))?;
        if name.is_empty() {
            return Err((INVALID_PARAMS, "cookie name must not be empty".to_string()));
        }
        let value = obj
            .get("value")
            .and_then(Value::as_str)
            .ok_or((INVALID_PARAMS, "cookie value is required".to_string()))?;
        if obj.contains_key("partitionKey") {
            return Err((INVALID_PARAMS, "partitionKey is not supported".to_string()));
        }
        let same_site = match obj.get("sameSite").and_then(Value::as_str) {
            None => None,
            Some(s) if s.eq_ignore_ascii_case("strict") => Some("Strict".to_string()),
            Some(s) if s.eq_ignore_ascii_case("lax") => Some("Lax".to_string()),
            Some(s) if s.eq_ignore_ascii_case("none") => Some("None".to_string()),
            Some(_) => {
                return Err((
                    INVALID_PARAMS,
                    "sameSite must be Strict, Lax or None".to_string(),
                ));
            }
        };
        let expires = match obj.get("expires").and_then(Value::as_f64) {
            None => None,
            Some(e) if e < 0.0 => None,
            Some(0.0) => Some(std::time::UNIX_EPOCH),
            Some(e) => Some(
                std::time::UNIX_EPOCH
                    .checked_add(std::time::Duration::from_secs(e as u64))
                    .ok_or((INVALID_PARAMS, "expires is out of range".to_string()))?,
            ),
        };
        let http_only = obj
            .get("httpOnly")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        // The domain/path/secure of a cookie are derived from
        // `url` when one is present — and any `domain`/`path`
        // sent ALONGSIDE it are IGNORED. That is not sloppiness:
        // Playwright's `rewriteCookies` derives domain/path from
        // the url and `toChromiumCookie` then forwards `url`
        // TOGETHER with the derived domain/path on the wire, so
        // the driver itself sends all three (the plan §3.7
        // "either url or domain" rule was read off the driver's
        // INPUT-side asserts, not the wire shape — corrected
        // here; see docs/CONTEXT_ISOLATION_EVALUATION.md §9).
        // Chrome likewise derives from the url. A cookie with
        // neither url nor domain is still an error.
        let (domain, host_only, path, secure) = match (
            obj.get("url").and_then(Value::as_str),
            obj.get("domain").and_then(Value::as_str),
        ) {
            (Some(url), _) => {
                let parsed = veyra_core::parse_url(url).map_err(|_| {
                    (INVALID_PARAMS, format!("cookie url is not a valid URL: {url}"))
                })?;
                if matches!(parsed.scheme.as_str(), "about" | "data") {
                    return Err((
                        INVALID_PARAMS,
                        format!("cookie url scheme is not supported: {}", parsed.scheme),
                    ));
                }
                let host = parsed.host.to_ascii_lowercase();
                let path = veyra_engine_api::default_cookie_path(&parsed.path);
                let secure = parsed.scheme == "https";
                (Some(host), true, path, secure)
            }
            (None, Some(domain)) => {
                let domain = domain
                    .trim_start_matches('.')
                    .to_ascii_lowercase();
                if domain.is_empty() {
                    return Err((INVALID_PARAMS, "cookie domain must not be empty".to_string()));
                }
                let path = obj
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("/")
                    .to_string();
                let secure = obj
                    .get("secure")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                (Some(domain), false, path, secure)
            }
            (None, None) => {
                return Err((
                    INVALID_PARAMS,
                    "cookie must have either url or domain".to_string(),
                ));
            }
        };
        out.push(CookieInput {
            name: name.to_string(),
            value: value.to_string(),
            domain,
            host_only,
            path,
            expires,
            secure,
            http_only,
            same_site,
        });
    }
    Ok(out)
}

/// A `TcpStream` with bytes already read from it prepended
/// (leftover from the request-head read, when one `read()` returned
/// more than the head). `from_raw_socket` needs one stream that
/// yields the leftover first, then the socket.
struct PrependedStream {
    prefix: std::io::Cursor<Vec<u8>>,
    stream: TcpStream,
}

impl PrependedStream {
    fn new(prefix: Vec<u8>, stream: TcpStream) -> Self {
        PrependedStream {
            prefix: std::io::Cursor::new(prefix),
            stream,
        }
    }
}

impl AsyncRead for PrependedStream {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        if (self.prefix.position() as usize) < self.prefix.get_ref().len() {
            let inner = self.prefix.get_ref();
            let pos = self.prefix.position() as usize;
            let avail = &inner[pos..];
            let n = avail.len().min(buf.remaining());
            buf.put_slice(&avail[..n]);
            self.prefix.set_position((pos + n) as u64);
            return std::task::Poll::Ready(Ok(()));
        }
        std::pin::Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for PrependedStream {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<io::Result<usize>> {
        std::pin::Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        std::pin::Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        std::pin::Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// Plain HTTP: `GET /json/version`, `GET /json/list`, 404 for
/// anything else. Always `Connection: close` — the clients that
/// fetch these endpoints (puppeteer, playwright) do one GET per
/// connection.
async fn handle_http(stream: TcpStream, method: &str, path: &str, state: Arc<ServerState>) {
    let mut stream = stream;
    // Playwright's `connectOverCDP` requests `/json/version/`
    // (trailing slash); Chrome's own clients use the bare path.
    // Both are accepted — a trailing slash is not a different
    // resource here.
    let path = path.strip_suffix('/').unwrap_or(path);
    let (status, body): (u16, String) = match (method, path) {
        ("GET", "/json/version") => match state.actor.get_version().await {
            Some(version) => (200, version.to_json_list().to_string()),
            None => (500, json!({ "error": "server shutting down" }).to_string()),
        },
        ("GET", "/json/list") => match state.actor.list_targets().await {
            Some(targets) => {
                let mut entries: Vec<ListEntry> = vec![ListEntry {
                    description: String::new(),
                    devtools_frontend_url: None,
                    id: state.browser_id.clone(),
                    title: String::new(),
                    kind: "browser".to_string(),
                    url: String::new(),
                    ws_url: state.browser_ws_url(),
                }];
                for target in targets {
                    entries.push(ListEntry {
                        description: String::new(),
                        devtools_frontend_url: None,
                        id: target.target_id.clone(),
                        title: target.title.clone(),
                        kind: target.kind.clone(),
                        url: target.url.clone(),
                        ws_url: state.page_ws_url(
                            target.target_id.parse().unwrap_or(0),
                        ),
                    });
                }
                (200, serde_json::to_string(&entries).unwrap_or_default())
            }
            None => (500, json!({ "error": "server shutting down" }).to_string()),
        },
        _ => (404, json!({ "error": "not found" }).to_string()),
    };
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        _ => "Internal Server Error",
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.flush().await;
    // Dropping the stream closes the connection (`Connection: close`).
}

/// WebSocket upgrade: validate the path, run tungstenite's own
/// handshake (`create_response` computes `Sec-WebSocket-Accept`),
/// then hand the socket to `WebSocketStream`.
async fn handle_websocket(
    stream: TcpStream,
    leftover: Vec<u8>,
    method: &str,
    path: &str,
    headers: &[(String, String)],
    state: Arc<ServerState>,
) {
    // Route first: only the two session paths exist.
    let kind = if path == format!("/devtools/browser/{}", state.browser_id) {
        ConnKind::Browser
    } else if let Some(rest) = path.strip_prefix("/devtools/page/") {
        let (id, query) = match rest.split_once('?') {
            Some((id, query)) => (id, query),
            None => (rest, ""),
        };
        let token_ok = query.split('&').any(|pair| {
            pair.strip_prefix("token=") == Some(state.page_token.as_str())
        });
        if !token_ok {
            respond_http_error(stream, 403, "missing or bad token").await;
            return;
        }
        match id.parse::<u64>() {
            Ok(target_id) => ConnKind::Page(target_id),
            Err(_) => {
                respond_http_error(stream, 404, "unknown target").await;
                return;
            }
        }
    } else {
        // M202 H12: any other /devtools/* path is a missing or
        // wrong token (bare /devtools/browser/, guessed id) —
        // 403, not 404, so auth failure is unambiguous.
        respond_http_error(stream, 403, "missing or bad token").await;
        return;
    };
    if method != "GET" {
        respond_http_error(stream, 405, "method not allowed").await;
        return;
    }
    // Build a tungstenite request from the parsed head and let
    // tungstenite validate the handshake and compute the accept key.
    let mut builder = HttpRequest::builder().method("GET").uri(path);
    for (name, value) in headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    let request = match builder.body(()) {
        Ok(req) => req,
        Err(_) => {
            respond_http_error(stream, 400, "bad request").await;
            return;
        }
    };
    let response = match create_response(&request) {
        Ok(resp) => resp,
        Err(_) => {
            respond_http_error(stream, 400, "bad WebSocket handshake").await;
            return;
        }
    };
    let mut response_text = format!(
        "HTTP/1.1 {} {}\r\n",
        response.status().as_u16(),
        response.status().canonical_reason().unwrap_or("")
    );
    for (name, value) in response.headers() {
        response_text.push_str(&format!(
            "{}: {}\r\n",
            name.as_str(),
            value.to_str().unwrap_or("")
        ));
    }
    response_text.push_str("\r\n");
    let mut stream = stream;
    if stream.write_all(response_text.as_bytes()).await.is_err() {
        return;
    }
    let _ = stream.flush().await;
    let ws = WebSocketStream::from_raw_socket(
        PrependedStream::new(leftover, stream),
        Role::Server,
        None,
    )
    .await;
    run_connection(ws, state, kind).await;
}

async fn respond_http_error(mut stream: TcpStream, status: u16, message: &str) {
    let body = json!({ "error": message }).to_string();
    let reason = HttpStatus::from_u16(status)
        .map(|s| s.canonical_reason().unwrap_or(""))
        .unwrap_or("");
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.flush().await;
}

// ---------------------------------------------------------------------------
// Connections, sessions, dispatch
// ---------------------------------------------------------------------------

/// Which target a WS connection is bound to. A browser connection
/// has no target of its own; its commands either address the
/// Browser/Target domains or carry a `sessionId` for an attached
/// target. A page connection is bound to one target; its commands
/// without a `sessionId` address that target.
#[derive(Debug, Clone, Copy)]
enum ConnKind {
    Browser,
    Page(u64),
}

/// One attached target session on a connection. Sessions are
/// per-connection (a `sessionId` from one browser connection
/// means nothing on another). The execution context id is global
/// and unique per session.
#[derive(Debug)]
struct Session {
    target_id: Option<u64>,
    /// M120: this session is attached to a dedicated-worker
    /// target (not a page). `Runtime.evaluate` /
    /// `callFunctionOn` on it route to the worker runtime
    /// (see `worker_target`), and object results never carry
    /// a node subtype (a worker has no DOM).
    is_worker: bool,
    context_id: u32,
    page_enabled: bool,
    /// M214: `Page.setInterceptFileChooserDialog {enabled}` —
    /// fileChooserOpened events go only to intercepting
    /// sessions (Playwright enables it when a fileChooser
    /// listener exists).
    intercept_file_chooser: bool,
    /// M226: pending intercepted chooser (frame, backendNodeId)
    /// for `Page.handleFileChooser`.
    pending_file_chooser: Option<(Option<u64>, u64)>,
    runtime_enabled: bool,
    lifecycle_enabled: bool,
    /// `DOM.enable` was called on this session (M27). Recorded
    /// like `runtime_enabled`; the DOM methods work regardless
    /// (Chrome also serves them without `enable`), but the flag
    /// documents the client's interest.
    dom_enabled: bool,
    /// `Accessibility.enable` was called on this session
    /// (M153). Unlike `dom_enabled`, this one is ENFORCED:
    /// the live protocol text requires `enable()` before
    /// `getRootAXNode`, `getAXNodeAndAncestors` and
    /// `getChildAXNodes` (those three error `-32602` without
    /// it); `getPartialAXTree`, `getFullAXTree` and
    /// `queryAXTree` work without it.
    ax_enabled: bool,
    /// M163 D3: AX nodes this session has already seen,
    /// backend DOM id → last-serialized `AXNode` JSON, as
    /// recorded from the six query methods' responses. The
    /// post-command `nodesUpdated` diff compares a fresh
    /// full-tree build against this map: only nodes in here
    /// whose serialization changed are emitted ("previously
    /// requested"), and only then is the entry refreshed.
    /// CLEARED on every `LoadFired` (a new document re-mints
    /// backend ids from 1, so yesterday's entries would
    /// collide with today's nodes).
    ax_requested: HashMap<u64, Value>,
    /// `Network.enable` was called on this session (M39):
    /// Network events go only to sessions with this flag (see
    /// `event_texts`). `Network.getResponseBody` works
    /// regardless (Chrome also serves it without `enable`).
    network_enabled: bool,
    /// `Fetch.enable` was called on this session (M50): request
    /// pauses go to sessions with this flag (see `event_texts`).
    /// `fetch_patterns` are the enable-time `urlPattern`s
    /// (empty = pause everything, Chrome's no-patterns
    /// default); only `"Request"`-stage patterns are accepted
    /// at enable time.
    fetch_enabled: bool,
    fetch_patterns: Vec<String>,
    /// M146: this session asked for the auth stage
    /// (`Fetch.enable` with `handleAuthRequests: true`):
    /// `Fetch.authRequired` events go to sessions with this
    /// flag (see `event_texts`). Orthogonal to `fetch_patterns`
    /// — auth delivery is NOT pattern-filtered, Chrome's
    /// `handleAuthRequests` is independent of `patterns`.
    fetch_handle_auth: bool,
    /// Pauses awaiting a decision on this session (M50):
    /// interception id → the engine hook's answer channel. The
    /// first decision sent wins; the entry is removed when the
    /// client answers (`Fetch.continue/fulfill/failRequest`) or
    /// when the session dies (detach / target destroyed /
    /// disconnect — resolved to Continue, fail-open). M165:
    /// the channel is a `PauseDecision` — a second send from
    /// ANOTHER session is an honest "already resolved" error,
    /// not a silent `{}`.
    pending_interceptions: HashMap<String, PauseDecision>,
    /// M204 H13: isolated worlds created on this session via
    /// `Page.createIsolatedWorld` (e.g. Playwright's utility
    /// world) — REAL sandbox realms now, each with its own
    /// execution context id. They are re-created on every
    /// navigation: the `ContextsRecreated` broadcast re-emits
    /// a `executionContextCreated` for each of them, or the
    /// client waits forever for a context that will never
    /// come (Playwright's `utilityContext()` after a `goto`).
    worlds: Vec<WorldCtx>,
    /// M204 M13: `Log.enable` on this session — console
    /// entries also emit `Log.entryAdded`.
    log_enabled: bool,
    /// M204 M13: `Performance.enable` on this session.
    performance_enabled: bool,
    /// Child-frame execution contexts on this session (M179):
    /// frame id -> context id minted for it. A frame navigation
    /// mints a FRESH context id (Chrome shape); destruction
    /// removes the entry. `Runtime.evaluate` with a contextId
    /// in this map routes to the frame realm.
    frame_contexts: HashMap<u64, u32>,
    /// Isolated worlds created per child frame (M179),
    /// replayed on frame navigation like `worlds`.
    frame_worlds: HashMap<u64, Vec<WorldCtx>>,
    /// M224: active `Page.startScreencast` on this session.
    screencast: Option<Screencast>,
}

/// M224: per-session screencast state. One frame in flight:
/// `awaiting_ack` holds its sessionId until `screencastFrameAck`.
#[derive(Debug)]
struct Screencast {
    max_width: Option<u32>,
    max_height: Option<u32>,
    every_nth: u64,
    next_session_id: i64,
    awaiting_ack: Option<i64>,
    candidates: u64,
    last_hash: Option<u64>,
}

/// M204 H13: one isolated world on a session: the client
/// name, its unique execution context id, and the engine
/// sandbox key evaluations route to (main frame:
/// `cdp-world:{name}`; child frame: the engine's frame-world
/// key). Two sessions creating the same-named world share
/// the realm, Chrome's same-name semantics.
#[derive(Debug, Clone)]
struct WorldCtx {
    name: String,
    context_id: u32,
    key: String,
}

/// M204 H13: which realm a contextId / tagged objectId
/// names on a session.
#[derive(Debug, Clone)]
enum RealmRef {
    /// The top document's main world.
    Main,
    /// A child frame's main world.
    Frame(u64),
    /// An isolated world (main or child frame).
    World {
        context_id: u32,
        frame_id: Option<u64>,
        key: String,
    },
}

impl RealmRef {
    fn frame_id(&self) -> Option<u64> {
        match self {
            RealmRef::Main => None,
            RealmRef::Frame(f) => Some(*f),
            RealmRef::World { frame_id, .. } => *frame_id,
        }
    }
    fn world_key(&self) -> Option<String> {
        match self {
            RealmRef::World { key, .. } => Some(key.clone()),
            _ => None,
        }
    }
}

impl Session {
    fn new(target_id: Option<u64>) -> Self {
        Session {
            target_id,
            is_worker: false,
            context_id: next_context_id(),
            page_enabled: false,
            intercept_file_chooser: false,
            pending_file_chooser: None,
            runtime_enabled: false,
            lifecycle_enabled: false,
            dom_enabled: false,
            ax_enabled: false,
            ax_requested: HashMap::new(),
            network_enabled: false,
            fetch_enabled: false,
            fetch_patterns: vec![],
            fetch_handle_auth: false,
            pending_interceptions: HashMap::new(),
            worlds: vec![],
            log_enabled: false,
            performance_enabled: false,
            frame_contexts: HashMap::new(),
            frame_worlds: HashMap::new(),
            screencast: None,
        }
    }

    /// Whether this session pauses `url` (M50): Fetch enabled
    /// and (no patterns, or any pattern matches).
    fn fetch_matches(&self, url: &str) -> bool {
        self.fetch_enabled && fetch_patterns_match(&self.fetch_patterns, url)
    }

    /// M204 H13: get-or-create this session's WorldCtx for a
    /// child frame world name (minting its context id; the
    /// engine key is deterministic, the runtime itself is
    /// lazy-ensured by the engine on first evaluate).
    fn frame_world_ctx(&mut self, frame_id: u64, name: &str) -> WorldCtx {
        let entry = self.frame_worlds.entry(frame_id).or_default();
        if let Some(w) = entry.iter().find(|w| w.name == name) {
            return w.clone();
        }
        let w = WorldCtx {
            name: name.to_string(),
            context_id: next_context_id(),
            key: Engine::frame_world_key(frame_id, name),
        };
        entry.push(w.clone());
        w
    }

    /// Resolve every pending pause to Continue (M50 fail-open):
    /// session detach / target destroyed / disconnect must
    /// never leave the engine thread blocked in a hook.
    fn resolve_pending_to_continue(&mut self) {
        for (_, tx) in self.pending_interceptions.drain() {
            let _ = tx.send(InterceptDecision::cont());
        }
    }
}

/// Which session a message addresses. `Browser` = the browser
/// connection itself (no target); `Default` = a page
/// connection's implicit session; `Named` = an explicit
/// `attachToTarget` session by id.
#[derive(Debug, Clone)]
enum SessionKey {
    Browser,
    Default,
    Named(String),
}

/// One WS connection: its sessions, its Target-domain flags, and
/// the state it needs to dispatch. Created per accepted socket.
struct Connection {
    state: Arc<ServerState>,
    /// M201 H14: unpredictable per-connection id; scopes
    /// init-script ownership for default/browser sessions.
    conn_id: String,
    /// Sessions by `sessionId` (explicit `attachToTarget` only).
    sessions: HashMap<String, Session>,
    /// The implicit session of a page connection (its target).
    /// Browser connections have none.
    default_session: Option<Session>,
    /// `Target.setDiscoverTargets(true)` on this connection.
    discover: bool,
    /// `Target.setAutoAttach(true)` on this connection (flat mode).
    auto_attach: bool,
    /// Worker CDP target id → owning tab id (M120): the
    /// attach/detach of a worker is routed to its OWNING
    /// page's session(s) (Chrome: a worker is a child target
    /// of its page — the page session's auto-attach covers
    /// it, the browser session's does not), so the arm that
    /// detaches a worker needs the tab id after the worker
    /// record is gone. Filled in `worker_created_texts`,
    /// removed in the `Destroyed` arm.
    worker_parents: HashMap<u64, u64>,
    /// Messages that arrived while a navigate was awaiting
    /// (M50): `await_with_live_events` dispatches Fetch actions
    /// inline and buffers everything else here; `handle_message`
    /// re-dispatches them in order after the navigate's response
    /// is built. Commands are serialized per connection, so this
    /// is only ever filled mid-navigate.
    buffered: Vec<String>,
    /// Targets whose `LoadFired` was seen since the last
    /// post-command step (M163 revised): `event_texts` is sync
    /// and cannot fetch the AX root, so the `LoadFired` arm
    /// only records the target here; the `ax_load_complete`
    /// post-step drains it and emits `loadComplete` with the
    /// root fetched from the actor — after the navigate reply
    /// is determined, so the fetch can never delay the reply
    /// or split the trio out of the response batch.
    pending_ax_load: HashSet<u64>,
    /// Texts of final-burst events (`InfoChanged` /
    /// `ContextsRecreated` / `LoadFired`) consumed by
    /// `await_with_live_events` during a wait (M163 fix
    /// round): they must reach the client strictly AFTER the
    /// command's response, never bundled with it — a raw-WS
    /// client that attaches its `loadEventFired` listener
    /// only after the navigate promise resolves misses the
    /// event when response + event arrive in one synchronous
    /// `ws` parse burst (`cdp-media-query` regressed 8/8 →
    /// 4/9 on the first M163 build). The outer loop flushes
    /// this stash after a real time gap from the response
    /// send (deadline in `pending_trio_due`, M163 fix
    /// round 2 — round 1's `yield_now` was only a task
    /// boundary, not a packet boundary). Rendering happens
    /// at consume time, so the `LoadFired` arm's
    /// `pending_ax_load` side effect still lands before the
    /// post-step (Defect B stays fixed).
    /// M163 fix round 2b: this stash holds ONLY `LoadFired`
    /// texts now — `InfoChanged` / `ContextsRecreated` go to
    /// `pending_prompt` instead (see there): delaying the
    /// context-recreated pair 5ms broke Playwright's immediate
    /// next `evaluate` after a navigation.
    pending_trio: Vec<String>,
    /// Texts of `InfoChanged` / `ContextsRecreated` consumed
    /// by `await_with_live_events` during a wait (M163 fix
    /// round 2b): unlike `LoadFired`, these must reach the
    /// client PROMPTLY — Playwright replaces its world
    /// contexts on navigation and waits for the
    /// `executionContextDestroyed` / `Created` pair before any
    /// `evaluate`. The outer loop flushes this stash in the
    /// next `select!` iteration with no delay (a `yield_now`
    /// branch, the round-1 delivery path that passed 230/230).
    pending_prompt: Vec<String>,
    /// When the `pending_trio` stash may be flushed (M163 fix
    /// round 2): `Instant::now() + 5ms`, armed in the outer
    /// loop's message arm once the response that ended the
    /// wait is sent. Stored, not recomputed, so other
    /// `select!` branches firing first cannot reset it.
    /// `None` means no deadline is armed (stash empty, or
    /// filled without a response on the shutdown path — the
    /// flush branch then sends at once).
    pending_trio_due: Option<tokio::time::Instant>,
    /// M204 H16: this connection lagged the event broadcast
    /// and missed events — close it after the current reply
    /// instead of letting the client wait forever on a
    /// desynced event stream.
    close_after_reply: bool,
}

/// Whether `patterns` match `url` (M165): the CDP pause
/// matcher's request-phase predicate — the same function
/// `Session::fetch_matches` uses, so the registered matcher
/// and the arm can never disagree (D1's invariant). No
/// patterns = pause everything.
fn fetch_patterns_match(patterns: &[String], url: &str) -> bool {
    patterns.is_empty() || patterns.iter().any(|p| url_pattern_matches(p, url))
}

/// Build a CDP session's pause matcher (M165 D1): the arm's
/// own predicate, snapshotted — `fetch_patterns_match` for
/// the request phase, the `fetch_handle_auth` flag
/// (target-wide, NOT URL-filtered — M146 §1) for auth, and
/// never for the response phase (CDP has no response-stage
/// support). `fetch_enabled` is true by construction while
/// the session is registered, so it is not re-checked here.
fn cdp_pause_matcher(patterns: Vec<String>, handle_auth: bool) -> PauseMatcher {
    Arc::new(move |q: &PauseQuery| match q.phase {
        InterceptPhase::Request => fetch_patterns_match(&patterns, &q.url),
        InterceptPhase::Auth => handle_auth,
        InterceptPhase::Response => false,
    })
}

impl Connection {
    fn new(state: Arc<ServerState>, kind: ConnKind) -> Self {
        let default_session = match kind {
            ConnKind::Page(target_id) => Some(Session::new(Some(target_id))),
            ConnKind::Browser => None,
        };
        Connection {
            state,
            conn_id: veyra_core::random_token(),
            sessions: HashMap::new(),
            default_session,
            discover: false,
            auto_attach: false,
            worker_parents: HashMap::new(),
            buffered: vec![],
            pending_ax_load: HashSet::new(),
            pending_trio: vec![],
            pending_prompt: vec![],
            pending_trio_due: None,
            close_after_reply: false,
        }
    }

    /// M204 H16: record a broadcast lag (events were missed)
    /// — log it and mark the connection for a controlled
    /// disconnect after the current reply.
    fn note_lagged(&mut self, skipped: u64) {
        eprintln!(
            "veyra devtools: CDP connection {} lagged the event broadcast              ({skipped} events missed); disconnecting",
            self.conn_id
        );
        self.close_after_reply = true;
    }

    fn next_session_id() -> String {
        format!("veyra-{}", veyra_core::random_token())
    }

    /// Attach a new session to `target_id` and return its id plus
    /// the `Runtime.executionContextCreated` event for it (the
    /// context exists from the moment the session is established).
    /// The caller decides whether to also emit
    /// `Target.attachedToTarget`: auto-attach does, an explicit
    /// `attachToTarget` does not (its response IS the
    /// acknowledgement).
    /// Create a session on this connection without emitting any
    /// event. Used by `attach_session` (page targets) and
    /// directly for the browser target (which has no execution
    /// context, so no `executionContextCreated` is ever sent
    /// for it).
    fn new_session(&mut self, target_id: Option<u64>) -> String {
        let session_id = Self::next_session_id();
        self.sessions
            .insert(session_id.clone(), Session::new(target_id));
        session_id
    }

    fn attach_session(&mut self, target_id: u64, target: &TargetInfo) -> (String, Vec<String>) {
        let session_id = self.new_session(Some(target_id));
        // M120: a worker target's session evaluates in the
        // worker runtime (see `worker_target`).
        if target.kind == "worker" {
            if let Some(session) = self.sessions.get_mut(&session_id) {
                session.is_worker = true;
            }
        }
        let context_id = self.sessions[&session_id].context_id;
        let event = CdpEvent::for_session(
            "Runtime.executionContextCreated",
            &session_id,
            json!({
                "context": {
                    "id": context_id,
                    "origin": origin_of(&target.url),
                    "name": "",
                    "auxData": {
                        "isDefault": true,
                        "type": "default",
                        "frameId": ServerState::frame_id(target_id),
                    },
                },
            }),
        );
        (session_id, vec![event.to_text()])
    }

    /// Remove a session by id. Returns its target (if any) and
    /// execution context id, so the caller can emit
    /// `executionContextDestroyed` for it.
    fn detach_session(&mut self, session_id: &str) -> Option<(Option<u64>, u32)> {
        let mut session = self.sessions.remove(session_id)?;
        // M50: a detached session must not leave the engine
        // thread blocked in a hook — resolve its pauses to
        // Continue, and drop its Fetch-enable refcount (the
        // hook un-arms when the last session on the target
        // lets go).
        if session.fetch_enabled {
            if let Some(target_id) = session.target_id {
                // M165 D4: the matcher rides the refcount
                // transition — a detached session must not
                // leave a matcher behind (a later pause would
                // wait for a dead session).
                self.state.actor.unregister_pause_matcher(
                    target_id,
                    PauseSide::Cdp,
                    &session.context_id.to_string(),
                );
                self.state.actor.set_interception_enabled(target_id, false);
                if session.fetch_handle_auth {
                    self.state.set_auth_enabled(target_id, false);
                }
            }
        }
        session.resolve_pending_to_continue();
        Some((session.target_id, session.context_id))
    }

    /// Resolve every pending pause on EVERY session of this
    /// connection to Continue (M50 fail-open): called when the
    /// WebSocket disconnects, so no engine thread is left
    /// blocked in a hook. Also drops the Fetch-enable refcount
    /// for each target that had Fetch enabled here.
    fn resolve_all_pending(&mut self) {
        for (_, session) in self.sessions.iter_mut() {
            if session.fetch_enabled {
                if let Some(target_id) = session.target_id {
                    // M165 D4: matcher rides the refcount transition.
                    let context_id = session.context_id;
                    self.state.actor.unregister_pause_matcher(
                        target_id,
                        PauseSide::Cdp,
                        &context_id.to_string(),
                    );
                    self.state.actor.set_interception_enabled(target_id, false);
                    if session.fetch_handle_auth {
                        self.state.set_auth_enabled(target_id, false);
                    }
                }
            }
            session.resolve_pending_to_continue();
        }
        if let Some(session) = &mut self.default_session {
            if session.fetch_enabled {
                if let Some(target_id) = session.target_id {
                    // M165 D4: matcher rides the refcount transition.
                    let context_id = session.context_id;
                    self.state.actor.unregister_pause_matcher(
                        target_id,
                        PauseSide::Cdp,
                        &context_id.to_string(),
                    );
                    self.state.actor.set_interception_enabled(target_id, false);
                    if session.fetch_handle_auth {
                        self.state.set_auth_enabled(target_id, false);
                    }
                }
            }
            session.resolve_pending_to_continue();
        }
    }

    /// Register this session's pause matcher (M165 D1/D4).
    /// The registry key is the session's `context_id`
    /// (process-wide unique per `Session`, minted in
    /// `Session::new`) — two default sessions on one target
    /// (two page connections to the same tab) must NOT share
    /// a key. Replaces any matcher already registered for
    /// this session on this target (a re-enable re-registers).
    fn register_pause_matcher(&self, session_key: &SessionKey) {
        let Some(session) = self.session(session_key) else {
            return;
        };
        let Some(target_id) = session.target_id else {
            return;
        };
        self.state.actor.register_pause_matcher(
            target_id,
            PauseSide::Cdp,
            &session.context_id.to_string(),
            cdp_pause_matcher(session.fetch_patterns.clone(), session.fetch_handle_auth),
        );
    }

    /// Take one pending pause's answer channel (M50): `-32602`
    /// when no pause with this id is outstanding on the session
    /// (unknown id, already answered, or answered on another
    /// session — pauses are per-session).
    fn take_pending(
        &mut self,
        session_key: &SessionKey,
        request_id: &str,
    ) -> Result<PauseDecision, (i64, String)> {
        match self.session_mut(session_key) {
            Some(session) => session.pending_interceptions.remove(request_id).ok_or((
                INVALID_PARAMS,
                format!("No interception with id {request_id}"),
            )),
            None => Err((
                INVALID_PARAMS,
                "this method requires an attached target session".to_string(),
            )),
        }
    }

    /// The four Fetch actions that resolve a pause (M50), shared
    /// by the `dispatch` arms and by the inline path in
    /// `await_with_live_events` (a pause can only be answered
    /// while a navigate is awaiting — the normal dispatch loop
    /// is not running then). Sync: answering a pause is one map
    /// lookup + one channel send; enabling/disabling touches
    /// the actor's shared refcount set, also sync.
    fn dispatch_fetch_action(
        &mut self,
        method: &str,
        params: &Value,
        session_key: &SessionKey,
    ) -> Result<Value, (i64, String)> {
        match method {
            "Fetch.continueRequest" => {
                self.require_target(session_key)?;
                let request_id = params
                    .get("requestId")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "requestId is required".to_string()))?;
                let url = params
                    .get("url")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string());
                let method_override = params
                    .get("method")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string());
                let headers = parse_fetch_headers(params.get("headers"))?;
                let post_data = params
                    .get("postData")
                    .and_then(Value::as_str)
                    .map(|s| s.as_bytes().to_vec());
                let tx = self.take_pending(session_key, request_id)?;
                // M165 D3: the pause may already be claimed by
                // another session's answer — a lost race is an
                // honest error, not a silent `{}`.
                if !tx.send(InterceptDecision::Continue {
                    url,
                    method: method_override,
                    headers,
                    post_data,
                }) {
                    return Err((
                        INVALID_PARAMS,
                        format!("Interception {request_id} already resolved"),
                    ));
                }
                Ok(json!({}))
            }
            "Fetch.fulfillRequest" => {
                self.require_target(session_key)?;
                let request_id = params
                    .get("requestId")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "requestId is required".to_string()))?;
                let status = params
                    .get("responseCode")
                    .and_then(Value::as_u64)
                    .ok_or((INVALID_PARAMS, "responseCode is required".to_string()))?;
                let status = u16::try_from(status).map_err(|_| {
                    (INVALID_PARAMS, "responseCode out of range".to_string())
                })?;
                // `responsePhrase` is accepted and ignored: the
                // engine derives `statusText` from the code.
                let _ = params.get("responsePhrase");
                let headers =
                    parse_fetch_headers(params.get("responseHeaders"))?.unwrap_or_default();
                let body = match params.get("body").and_then(Value::as_str) {
                    Some(b64) => decode_base64(b64)
                        .ok_or((INVALID_PARAMS, "body must be base64".to_string()))?,
                    None => vec![],
                };
                let tx = self.take_pending(session_key, request_id)?;
                // M165 D3: see `continueRequest` above.
                if !tx.send(InterceptDecision::Fulfill {
                    status,
                    headers,
                    body,
                }) {
                    return Err((
                        INVALID_PARAMS,
                        format!("Interception {request_id} already resolved"),
                    ));
                }
                Ok(json!({}))
            }
            "Fetch.failRequest" => {
                self.require_target(session_key)?;
                let request_id = params
                    .get("requestId")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "requestId is required".to_string()))?;
                let reason = params
                    .get("errorReason")
                    .and_then(Value::as_str)
                    .unwrap_or("Failed")
                    .to_string();
                let tx = self.take_pending(session_key, request_id)?;
                // M165 D3: see `continueRequest` above.
                if !tx.send(InterceptDecision::Fail {
                    error_reason: reason,
                }) {
                    return Err((
                        INVALID_PARAMS,
                        format!("Interception {request_id} already resolved"),
                    ));
                }
                Ok(json!({}))
            }
            "Fetch.continueWithAuth" => {
                self.require_target(session_key)?;
                let request_id = params
                    .get("requestId")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "requestId is required".to_string()))?;
                let challenge_response = params.get("authChallengeResponse").ok_or((
                    INVALID_PARAMS,
                    "authChallengeResponse is required".to_string(),
                ))?;
                let response = challenge_response
                    .get("response")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "authChallengeResponse.response is required".to_string()))?;
                let credentials = match response {
                    "ProvideCredentials" => {
                        let username = challenge_response
                            .get("username")
                            .and_then(Value::as_str)
                            .ok_or((INVALID_PARAMS, "authChallengeResponse.username is required".to_string()))?
                            .to_string();
                        let password = challenge_response
                            .get("password")
                            .and_then(Value::as_str)
                            .ok_or((INVALID_PARAMS, "authChallengeResponse.password is required".to_string()))?
                            .to_string();
                        Some((username, password))
                    }
                    // M64 precedent: `Default` and `CancelAuth`
                    // are observably identical in Veyra — neither
                    // sets credentials, the 401 resumes as
                    // received.
                    "Default" | "CancelAuth" => None,
                    other => {
                        return Err((
                            INVALID_PARAMS,
                            format!("unknown authChallengeResponse.response: {other}"),
                        ));
                    }
                };
                let tx = self.take_pending(session_key, request_id)?;
                // M165 D3: see `continueRequest` above.
                if !tx.send(InterceptDecision::ContinueWithAuth { credentials }) {
                    return Err((
                        INVALID_PARAMS,
                        format!("Interception {request_id} already resolved"),
                    ));
                }
                Ok(json!({}))
            }
            "Fetch.disable" => {
                let target_id = self.require_target(session_key)?;
                if let Some(session) = self.session_mut(session_key) {
                    // Fail-open FIRST: a pause outstanding on
                    // this session must resolve before the hook
                    // un-arms (otherwise the engine thread blocks
                    // on a pause nobody will ever answer).
                    session.resolve_pending_to_continue();
                    if session.fetch_enabled {
                        session.fetch_enabled = false;
                        session.fetch_patterns.clear();
                        let was_auth = session.fetch_handle_auth;
                        session.fetch_handle_auth = false;
                        // M165 D4: copy the registry key before
                        // the actor calls below (the session
                        // borrow ends at its last use).
                        let context_id = session.context_id;
                        if was_auth {
                            self.state.set_auth_enabled(target_id, false);
                        }
                        self.state.actor.unregister_pause_matcher(
                            target_id,
                            PauseSide::Cdp,
                            &context_id.to_string(),
                        );
                        self.state
                            .actor
                            .set_interception_enabled(target_id, false);
                    }
                }
                Ok(json!({}))
            }
            _ => Err((
                INVALID_PARAMS,
                format!("not a Fetch action: {method}"),
            )),
        }
    }

    /// Turn console entries produced by a command into
    /// `Runtime.consoleAPICalled` event texts for the session
    /// that issued the command (no polling — the actor diffs
    /// `Engine::console_logs` around the command). The event
    /// carries the session's execution context id.
    fn console_event_texts(
        &self,
        key: &SessionKey,
        entries: &[ConsoleEntry],
    ) -> Vec<String> {
        let mut out = vec![];
        let context_id = self.session_context(key).unwrap_or(0);
        for entry in entries {
            let params = json!({
                "type": console_level_to_cdp(entry.level),
                "args": [{ "type": "string", "value": entry.message }],
                "executionContextId": context_id,
                "timestamp": self.state.epoch_now(),
            });
            let event = match key {
                SessionKey::Named(session_id) => CdpEvent::for_session(
                    "Runtime.consoleAPICalled",
                    session_id,
                    params,
                ),
                _ => CdpEvent::new("Runtime.consoleAPICalled", params),
            };
            out.push(event.to_text());
        }
        // M204 M13: a session with `Log.enable` also gets the
        // same real console entries as `Log.entryAdded`.
        out.extend(self.log_entry_texts(key, entries));
        out
    }

    /// M204 M13: `Log.entryAdded` texts for real console
    /// entries, when the session enabled the Log domain.
    fn log_entry_texts(
        &self,
        key: &SessionKey,
        entries: &[ConsoleEntry],
    ) -> Vec<String> {
        if !self.session(key).map(|s| s.log_enabled).unwrap_or(false) {
            return vec![];
        }
        entries
            .iter()
            .map(|entry| {
                let level = match entry.level {
                    veyra_engine_api::ConsoleLevel::Error => "error",
                    veyra_engine_api::ConsoleLevel::Warn => "warning",
                    veyra_engine_api::ConsoleLevel::Info => "info",
                    veyra_engine_api::ConsoleLevel::Debug => "verbose",
                    veyra_engine_api::ConsoleLevel::Log => "info",
                };
                let params = json!({
                    "entry": {
                        "source": "javascript",
                        "level": level,
                        "text": entry.message,
                        "timestamp": self.state.epoch_now(),
                    },
                });
                let event = match key {
                    SessionKey::Named(session_id) => {
                        CdpEvent::for_session("Log.entryAdded", session_id, params)
                    }
                    _ => CdpEvent::new("Log.entryAdded", params),
                };
                event.to_text()
            })
            .collect()
    }

    /// M204 M13: metrics JSON — the engine's real subset plus
    /// a real epoch `Timestamp`. Heap/layout counters are
    /// absent, never fabricated.
    fn performance_metrics_json(
        &self,
        metrics: Vec<(String, f64)>,
    ) -> Vec<Value> {
        let mut out: Vec<Value> = metrics
            .into_iter()
            .map(|(name, value)| json!({ "name": name, "value": value }))
            .collect();
        out.push(json!({
            "name": "Timestamp",
            "value": self.state.epoch_now() / 1000.0,
        }));
        out
    }

    fn performance_metrics_text(
        &self,
        key: &SessionKey,
        metrics: Vec<(String, f64)>,
    ) -> String {
        let params = json!({
            "metrics": self.performance_metrics_json(metrics),
            "title": "",
        });
        let event = match key {
            SessionKey::Named(session_id) => {
                CdpEvent::for_session("Performance.metrics", session_id, params)
            }
            _ => CdpEvent::new("Performance.metrics", params),
        };
        event.to_text()
    }

    /// M96: turn script errors produced by a command into
    /// `Runtime.exceptionThrown` event texts for the session
    /// that issued the command — the exception sibling of
    /// `console_event_texts`, same diff, same (un)gating: the
    /// console events are not gated on `Runtime` enable
    /// (`runtime_enabled` is set but never read — pre-existing),
    /// so these are not either; both go only to the session
    /// that issued the command. `exceptionId` comes from the
    /// process-wide counter in `js_error_to_exception_details`
    /// (the plan's "per-target" wording does not match the
    /// helper: Chrome mints a fresh id per throw, and the
    /// helper is shared with the evaluate result mapping —
    /// reusing it keeps the two in agreement). `url` is the
    /// throwing script's URL when known, else the document
    /// URL (see `exception_url`). NO stack trace — Veyra has
    /// none, and the plan forbids faking one. `timestamp`
    /// uses `epoch_now` (seconds, float) like the other
    /// Runtime events.
    fn exception_event_texts(
        &self,
        key: &SessionKey,
        url: &str,
        errors: &[JsError],
    ) -> Vec<String> {
        let mut out = vec![];
        for err in errors {
            let params = json!({
                "exceptionDetails": js_error_to_exception_details(
                    err,
                    Some(exception_url(err, url)),
                ),
                "timestamp": self.state.epoch_now(),
            });
            let event = match key {
                SessionKey::Named(session_id) => CdpEvent::for_session(
                    "Runtime.exceptionThrown",
                    session_id,
                    params,
                ),
                _ => CdpEvent::new("Runtime.exceptionThrown", params),
            };
            out.push(event.to_text());
        }
        out
    }

    /// Resolve which session a message addresses. A `sessionId`
    /// that is not on this connection is an error — sessions never
    /// leak across connections.
    fn resolve_session(&self, req: &CdpRequest) -> Result<SessionKey, String> {
        match &req.session_id {
            Some(session_id) => {
                if self.sessions.contains_key(session_id) {
                    Ok(SessionKey::Named(session_id.clone()))
                } else {
                    Err(format!("Unknown session id: {session_id}"))
                }
            }
            None => {
                if self.default_session.is_some() {
                    Ok(SessionKey::Default)
                } else {
                    Ok(SessionKey::Browser)
                }
            }
        }
    }

    /// The target a session key addresses (`None` = the browser
    /// itself, no target). `Err` when the key names no session
    /// (cannot happen: keys come from `resolve_session`).
    fn session_target(&self, key: &SessionKey) -> Result<Option<u64>, (i64, String)> {
        match key {
            SessionKey::Browser => Ok(None),
            SessionKey::Default => Ok(self.default_session.as_ref().and_then(|s| s.target_id)),
            SessionKey::Named(id) => Ok(self
                .sessions
                .get(id)
                .and_then(|s| s.target_id)),
        }
    }

    /// The target a session key addresses, or a `-32602` error
    /// when the method needs a target and there is none (a
    /// browser-level message calling a Page/Runtime method).
    fn require_target(&self, key: &SessionKey) -> Result<u64, (i64, String)> {
        match self.session_target(key)? {
            Some(target_id) => Ok(target_id),
            None => Err((
                INVALID_PARAMS,
                "this method requires an attached target session".to_string(),
            )),
        }
    }

    /// M201 H14: init-script owner key for a session.
    fn init_owner(&self, key: &SessionKey) -> String {
        match key {
            SessionKey::Named(id) => format!("cdp-{id}"),
            _ => format!("cdp-conn-{}", self.conn_id),
        }
    }

    fn all_init_owners(&self) -> Vec<String> {
        let mut owners = vec![format!("cdp-conn-{}", self.conn_id)];
        owners.extend(self.sessions.keys().map(|id| format!("cdp-{id}")));
        owners
    }

    /// M201 H17: a frame-tagged objectId must belong to a
    /// frame of THIS session's target. M202: worker sessions
    /// are NOT exempt — a frame-tagged id on a worker session
    /// is always foreign (a worker realm has no frames; its
    /// own objectIds are bare and scoped by the worker
    /// routing), so it is refused instead of being silently
    /// reinterpreted in the worker realm.
    async fn check_frame_owner(
        &self,
        session_key: &SessionKey,
        frame_id: u64,
    ) -> Result<(), (i64, String)> {
        if self.session(session_key).is_some_and(|s| s.is_worker) {
            return Err((
                INVALID_PARAMS,
                "objectId does not belong to this session's target".to_string(),
            ));
        }
        let target_id = self.require_target(session_key)?;
        match self.state.actor.resolve_frame(frame_id).await {
            Some(Some(tab)) if tab == target_id => Ok(()),
            _ => Err((
                INVALID_PARAMS,
                "objectId does not belong to this session's target".to_string(),
            )),
        }
    }

    async fn dom_ids_checked(
        &self,
        params: &Value,
        session_key: &SessionKey,
    ) -> Result<
        (
            Option<u64>,
            Option<u64>,
            Option<JsObjectId>,
            Option<u64>,
            Option<String>,
        ),
        (i64, String),
    > {
        let ids = self.dom_ids(params, session_key)?;
        // M202 H17: a worker session has no DOM — node/backend/
        // frame-tagged ids are foreign to it, never reinterpreted.
        if self.session(session_key).is_some_and(|s| s.is_worker)
            && (ids.0.is_some() || ids.1.is_some() || ids.3.is_some() || ids.4.is_some())
        {
            return Err((
                INVALID_PARAMS,
                "objectId does not belong to this session's target".to_string(),
            ));
        }
        if let Some(frame_id) = ids.3 {
            self.check_frame_owner(session_key, frame_id).await?;
        }
        Ok(ids)
    }

    async fn ax_ids_checked(
        &self,
        params: &Value,
        session_key: &SessionKey,
    ) -> Result<
        (
            Option<u64>,
            Option<u64>,
            Option<JsObjectId>,
            Option<u64>,
            Option<String>,
        ),
        (i64, String),
    > {
        let ids = self.ax_ids(params, session_key)?;
        // M202 H17: a worker session has no DOM — node/backend/
        // frame-tagged ids are foreign to it, never reinterpreted.
        if self.session(session_key).is_some_and(|s| s.is_worker)
            && (ids.0.is_some() || ids.1.is_some() || ids.3.is_some() || ids.4.is_some())
        {
            return Err((
                INVALID_PARAMS,
                "objectId does not belong to this session's target".to_string(),
            ));
        }
        if let Some(frame_id) = ids.3 {
            self.check_frame_owner(session_key, frame_id).await?;
        }
        Ok(ids)
    }

    /// Immutable access to a session by key (`None` for the browser
    /// level, which has no session).
    fn session(&self, key: &SessionKey) -> Option<&Session> {
        match key {
            SessionKey::Browser => None,
            SessionKey::Default => self.default_session.as_ref(),
            SessionKey::Named(id) => self.sessions.get(id),
        }
    }

    /// Mutable access to a session by key (`None` for the browser
    /// level, which has no session to mutate).
    fn session_mut(&mut self, key: &SessionKey) -> Option<&mut Session> {
        match key {
            SessionKey::Browser => None,
            SessionKey::Default => self.default_session.as_mut(),
            SessionKey::Named(id) => self.sessions.get_mut(id),
        }
    }

    /// M224: any session wants a screencast capture tick.
    fn screencast_due(&self) -> bool {
        let due = |s: &Session| {
            s.screencast.as_ref().is_some_and(|sc| sc.awaiting_ack.is_none())
        };
        self.default_session.as_ref().is_some_and(due)
            || self.sessions.values().any(due)
    }

    /// M224: capture + emit due screencast frames (initial and
    /// on-change; unchanged raster emits nothing). Returns event
    /// texts to send. One frame in flight per session until ack.
    async fn screencast_tick(&mut self) -> Vec<String> {
        let mut jobs: Vec<(Option<String>, u64, Option<u32>, Option<u32>)> = vec![];
        if let Some(s) = &self.default_session {
            if let (Some(t), Some(sc)) = (s.target_id, &s.screencast) {
                if sc.awaiting_ack.is_none() {
                    jobs.push((None, t, sc.max_width, sc.max_height));
                }
            }
        }
        for (id, s) in &self.sessions {
            if let (Some(t), Some(sc)) = (s.target_id, &s.screencast) {
                if sc.awaiting_ack.is_none() {
                    jobs.push((Some(id.clone()), t, sc.max_width, sc.max_height));
                }
            }
        }
        let mut out = vec![];
        for (sid, target_id, mw, mh) in jobs {
            let frame = self.state.actor.screencast_frame(target_id, mw, mh).await;
            let Some(Ok(Some((png, _fw, _fh, sx, sy, vw, vh)))) = frame else {
                continue;
            };
            // FNV-1a over the encoded frame: change detection.
            let mut hash: u64 = 0xcbf29ce484222325;
            for b in &png {
                hash ^= *b as u64;
                hash = hash.wrapping_mul(0x100000001b3);
            }
            let session = match &sid {
                None => self.default_session.as_mut(),
                Some(id) => self.sessions.get_mut(id),
            };
            let Some(sc) = session.and_then(|s| s.screencast.as_mut()) else {
                continue;
            };
            if sc.last_hash == Some(hash) {
                continue;
            }
            sc.candidates += 1;
            if (sc.candidates - 1) % sc.every_nth != 0 {
                sc.last_hash = Some(hash);
                continue;
            }
            sc.last_hash = Some(hash);
            let frame_session = sc.next_session_id;
            sc.next_session_id += 1;
            sc.awaiting_ack = Some(frame_session);
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            let params = json!({
                "data": encode_base64(&png),
                "metadata": {
                    "offsetTop": 0,
                    "pageScaleFactor": 1,
                    "deviceWidth": vw,
                    "deviceHeight": vh,
                    "scrollOffsetX": sx,
                    "scrollOffsetY": sy,
                    "timestamp": ts,
                },
                "sessionId": frame_session,
            });
            let event = match &sid {
                None => CdpEvent::new("Page.screencastFrame", params),
                Some(id) => CdpEvent::for_session("Page.screencastFrame", id, params),
            };
            out.push(event.to_text());
        }
        out
    }

    /// M163 D3: record the AX nodes a query response carried
    /// into the session's `ax_requested` map (backend DOM id →
    /// serialized node). `getRootAXNode` returns a single
    /// `node`; the other five return `nodes[]`. Called on
    /// every successful query — recording does not need
    /// `enable()` (the query methods that work without it
    /// still show the client the tree), and emission is gated
    /// separately on `ax_enabled`.
    fn record_ax_response(session: &mut Session, value: &Value) {
        if let Some(node) = value.get("node") {
            Self::record_ax_node(session, node);
        }
        if let Some(nodes) = value.get("nodes").and_then(Value::as_array) {
            for node in nodes {
                Self::record_ax_node(session, node);
            }
        }
    }

    fn record_ax_node(session: &mut Session, node: &Value) {
        if let Some(backend) = node.get("backendDOMNodeId").and_then(Value::as_u64) {
            session.ax_requested.insert(backend, node.clone());
        }
    }

    /// M163 D3: the comparison form of a serialized AX node —
    /// the node JSON without `parentId`. `parentId` carries no
    /// mutation signal the diff needs (a reparent already
    /// changes the old and new parents' `childIds`, so both
    /// are emitted anyway), and a partial-tree response omits
    /// it for its subtree root — comparing it raw would emit
    /// that root on the first diff after any partial query,
    /// for a change that never happened.
    fn ax_canonical(node: &Value) -> Value {
        let mut c = node.clone();
        if let Value::Object(m) = &mut c {
            m.remove("parentId");
        }
        c
    }

    /// M163 D3: does the fresh serialization of a recorded node
    /// count as a change (emit it in `nodesUpdated`)? True when
    /// the canonical forms differ — EXCEPT the adopt case: a
    /// node recorded WITHOUT `childIds` (a partial response
    /// truncated its children, or it was a genuine leaf) that
    /// now HAS children is adopted silently (the caller still
    /// refreshes the recorded entry, so the NEXT change is
    /// caught) — flagging it would emit a node whose content
    /// never changed. A node recorded WITH `childIds` whose
    /// list changes is a real change (an append / removal
    /// inside it).
    fn ax_node_changed(old: &Value, new: &Value) -> bool {
        let old_c = Self::ax_canonical(old);
        let new_c = Self::ax_canonical(new);
        if old_c == new_c {
            return false;
        }
        if old.get("childIds").is_none() && new.get("childIds").is_some() {
            let mut old_nc = old_c;
            let mut new_nc = new_c;
            if let Value::Object(m) = &mut old_nc {
                m.remove("childIds");
            }
            if let Value::Object(m) = &mut new_nc {
                m.remove("childIds");
            }
            if old_nc == new_nc {
                return false;
            }
        }
        true
    }

    /// M163 D3: the post-command `nodesUpdated` step. Runs
    /// after EVERY command's dispatch (from `handle_message`)
    /// but short-circuits without touching the actor unless
    /// the session has AX state on a target — `ax_enabled`, or
    /// a non-empty recorded set (a session that queried and
    /// then disabled must still drain, or its AX cursor pins
    /// the mutation log and the log grows unboundedly). The
    /// drain is a cursor check (cheap when the log is empty);
    /// only a non-zero count rebuilds the tree and diffs. The
    /// returned texts ride the command's `extra` vec, after
    /// its response — like the console events.
    async fn ax_nodes_updated(&mut self, session_key: &SessionKey) -> Vec<String> {
        let (target_id, enabled) = match self.session(session_key) {
            Some(s)
                if s.target_id.is_some()
                    && (s.ax_enabled || !s.ax_requested.is_empty()) =>
            {
                (s.target_id.unwrap(), s.ax_enabled)
            }
            _ => return vec![],
        };
        let mutated = match self.state.actor.ax_mutation_count(target_id).await {
            Some(Some(n)) => n > 0,
            _ => false,
        };
        if !mutated || !enabled {
            return vec![];
        }
        let tree = match self.state.actor.ax_get_full_tree(target_id, None).await {
            Some(Ok(t)) => t,
            _ => return vec![],
        };
        let nodes = match tree.get("nodes").and_then(Value::as_array) {
            Some(n) => n,
            None => return vec![],
        };
        let mut changed: Vec<Value> = vec![];
        if let Some(session) = self.session_mut(session_key) {
            let mut seen = HashSet::new();
            for node in nodes {
                let Some(backend) = node.get("backendDOMNodeId").and_then(Value::as_u64) else {
                    continue;
                };
                seen.insert(backend);
                if let Some(old) = session.ax_requested.get(&backend) {
                    if Self::ax_canonical(old) != Self::ax_canonical(node) {
                        if Self::ax_node_changed(old, node) {
                            changed.push(node.clone());
                        }
                        session.ax_requested.insert(backend, node.clone());
                    }
                }
                // Never requested: never emitted, never recorded.
            }
            // A requested node that disappeared has no current
            // serialization — no removal entry (Tier 1); its
            // parent IS emitted with the updated children list.
            // Drop the stale entry so it can never false-match
            // a future node.
            session.ax_requested.retain(|k, _| seen.contains(k));
        }
        if changed.is_empty() {
            return vec![];
        }
        vec![CdpEvent::new(
            "Accessibility.nodesUpdated",
            json!({ "nodes": changed }),
        )
        .to_text()]
    }

    /// M163 revised: the `loadComplete` post-command step —
    /// the sibling of `ax_nodes_updated`. Drains
    /// `pending_ax_load` (targets whose `LoadFired` the
    /// `event_texts` arm recorded since the last step) and,
    /// for each target with at least one `ax_enabled` session,
    /// fetches the new document's root via the actor and emits
    /// `Accessibility.loadComplete` (`{"root": ...}`) to those
    /// sessions (named + default), per-session addressed so
    /// `with_session_id` leaves the ids alone. Runs AFTER the
    /// dispatch returned, so the root fetch (one full-tree
    /// build, ~3 ms) delays only the send of the complete
    /// response batch — it can never delay the navigate reply
    /// itself or split `loadEventFired` out of the batch (the
    /// defect that broke Playwright's post-goto `evaluate` in
    /// the first M163 build). A target with no `ax_enabled`
    /// session drains with no actor call. A failed root fetch
    /// (no document) sends nothing for that target. A load
    /// that arrived via the outer loop (evaluate-triggered
    /// navigation, not a navigate command) drains on the NEXT
    /// command's step — the event still fires, one command
    /// late.
    async fn ax_load_complete(&mut self) -> Vec<String> {
        if self.pending_ax_load.is_empty() {
            return vec![];
        }
        let targets: Vec<u64> = self.pending_ax_load.drain().collect();
        let mut out = vec![];
        for target_id in targets {
            let any_enabled = self
                .sessions
                .values()
                .any(|s| s.target_id == Some(target_id) && s.ax_enabled)
                || self
                    .default_session
                    .as_ref()
                    .is_some_and(|s| s.target_id == Some(target_id) && s.ax_enabled);
            if !any_enabled {
                continue;
            }
            let Some(Ok(tree)) = self.state.actor.ax_get_root_node(target_id).await else {
                continue;
            };
            let Some(root) = tree.get("node").cloned() else {
                continue;
            };
            for (session_id, session) in self.sessions.iter() {
                if session.target_id == Some(target_id) && session.ax_enabled {
                    out.push(
                        CdpEvent::for_session(
                            "Accessibility.loadComplete",
                            session_id,
                            json!({ "root": root }),
                        )
                        .to_text(),
                    );
                }
            }
            if let Some(session) = &self.default_session {
                if session.target_id == Some(target_id) && session.ax_enabled {
                    out.push(
                        CdpEvent::new(
                            "Accessibility.loadComplete",
                            json!({ "root": root }),
                        )
                        .to_text(),
                    );
                }
            }
        }
        out
    }

    /// The execution context id of a session key (`None` for the
    /// browser level).
    fn session_context(&self, key: &SessionKey) -> Option<u32> {
        match key {
            SessionKey::Browser => None,
            SessionKey::Default => self.default_session.as_ref().map(|s| s.context_id),
            SessionKey::Named(id) => self.sessions.get(id).map(|s| s.context_id),
        }
    }

    /// Resolve a `contextId` param to a realm (M179, M204
    /// H13): the session's main context, a child frame's
    /// context, or an isolated world's context. `None` =
    /// unknown context id.
    fn realm_for_context(&self, key: &SessionKey, context_id: u64) -> Option<RealmRef> {
        let session = self.session(key)?;
        if context_id == session.context_id as u64 {
            return Some(RealmRef::Main);
        }
        if let Some(w) = session.worlds.iter().find(|w| w.context_id as u64 == context_id) {
            return Some(RealmRef::World {
                context_id: w.context_id,
                frame_id: None,
                key: w.key.clone(),
            });
        }
        for (frame_id, worlds) in &session.frame_worlds {
            if let Some(w) = worlds.iter().find(|w| w.context_id as u64 == context_id) {
                return Some(RealmRef::World {
                    context_id: w.context_id,
                    frame_id: Some(*frame_id),
                    key: w.key.clone(),
                });
            }
        }
        session
            .frame_contexts
            .iter()
            .find(|(_, ctx)| **ctx as u64 == context_id)
            .map(|(frame_id, _)| RealmRef::Frame(*frame_id))
    }

    /// M204 H13: the world a `w<context_id>:<id>` objectId
    /// names on this session, if it is one of ours.
    fn world_for_tag(&self, key: &SessionKey, context_id: u64) -> Option<RealmRef> {
        match self.realm_for_context(key, context_id) {
            Some(r @ RealmRef::World { .. }) => Some(r),
            _ => None,
        }
    }

    /// M179: a frame-realm objectId carries its frame
    /// (`f<frame_id>:<id>`) — CDP objectIds are context-scoped
    /// in Chrome and Playwright's `callFunctionOn` sends the
    /// objectId WITHOUT an executionContextId, so the realm
    /// must travel in the id itself. Main-realm ids stay bare
    /// numbers (byte-identical to before).
    fn frame_object_id(frame_id: u64, id: u64) -> String {
        format!("f{frame_id}:{id}")
    }

    fn parse_frame_object_id(raw: &str) -> Option<(u64, u64)> {
        let rest = raw.strip_prefix('f')?;
        let (frame, id) = rest.split_once(':')?;
        Some((frame.parse().ok()?, id.parse().ok()?))
    }

    /// M204 H13: an isolated-world objectId carries its
    /// context (`w<context_id>:<id>`) — refs are per-realm,
    /// and `callFunctionOn` sends the objectId without an
    /// executionContextId, so the realm travels in the id
    /// (the M179 frame-tag shape).
    fn world_object_id(context_id: u32, id: u64) -> String {
        format!("w{context_id}:{id}")
    }

    fn parse_world_object_id(raw: &str) -> Option<(u64, u64)> {
        let rest = raw.strip_prefix('w')?;
        let (context, id) = rest.split_once(':')?;
        Some((context.parse().ok()?, id.parse().ok()?))
    }

    /// Parse any objectId form into (numeric id, realm):
    /// bare = main, `f<frame>:<id>` = frame realm,
    /// `w<context>:<id>` = isolated world. A world tag this
    /// session does not own is an honest error, never a
    /// reinterpretation in another realm.
    fn parse_object_id(
        &self,
        key: &SessionKey,
        raw: &str,
    ) -> Result<(u64, RealmRef), (i64, String)> {
        if let Some((frame_id, numeric)) = Self::parse_frame_object_id(raw) {
            return Ok((numeric, RealmRef::Frame(frame_id)));
        }
        if let Some((context_id, numeric)) = Self::parse_world_object_id(raw) {
            return match self.world_for_tag(key, context_id) {
                Some(realm) => Ok((numeric, realm)),
                None => Err((
                    INVALID_PARAMS,
                    format!("no execution context with id {context_id}"),
                )),
            };
        }
        raw.parse::<u64>()
            .map(|n| (n, RealmRef::Main))
            .map_err(|_| (INVALID_PARAMS, format!("invalid objectId: {raw}")))
    }

    /// Tag a RemoteObject's objectId for its realm (M179
    /// frame form, M204 world form; main stays bare).
    fn tag_realm_object(object: &mut Value, realm: &RealmRef) {
        let prefix = match realm {
            RealmRef::Main => return,
            RealmRef::Frame(frame_id) => format!("f{frame_id}:"),
            RealmRef::World { context_id, .. } => format!("w{context_id}:"),
        };
        if let Some(map) = object.as_object_mut() {
            if let Some(id) = map
                .get("objectId")
                .and_then(Value::as_str)
                .map(|s| s.to_string())
            {
                if let Ok(numeric) = id.parse::<u64>() {
                    map.insert("objectId".to_string(), json!(format!("{prefix}{numeric}")));
                }
            }
        }
    }

    /// Parse a `DOM.*` node-id triple: exactly one of `nodeId`,
    /// `backendNodeId`, `objectId` (objectId first by plan §3 —
    /// the caller passes the tuple straight to the actor). A
    /// non-integer id is treated as absent; zero ids given is
    /// `INVALID_PARAMS`.
    fn dom_ids(
        &self,
        params: &Value,
        session_key: &SessionKey,
    ) -> Result<
        (
            Option<u64>,
            Option<u64>,
            Option<JsObjectId>,
            Option<u64>,
            Option<String>,
        ),
        (i64, String),
    > {
        // M225 Low: a present-but-non-integer id is an error, not
        // absent. nodeId+backendNodeId together stay legal (drivers
        // send both); objectId combined with either is ambiguous.
        let strict_id = |key: &str| -> Result<Option<u64>, (i64, String)> {
            match params.get(key) {
                None => Ok(None),
                Some(v) => v.as_u64().map(Some).ok_or((
                    INVALID_PARAMS,
                    format!("{key} must be a non-negative integer"),
                )),
            }
        };
        let node_id = strict_id("nodeId")?;
        let backend_node_id = strict_id("backendNodeId")?;
        if params.get("objectId").is_some()
            && !params.get("objectId").unwrap().is_string()
        {
            return Err((INVALID_PARAMS, "objectId must be a string".to_string()));
        }
        // objectId+backendNodeId together stay legal too:
        // Puppeteer's uploadFile sends both (regression-proven).
        // M184: a child-frame objectId is frame-tagged
        // (`f<frame_id>:<id>`); M204 H13: an isolated-world
        // objectId is world-tagged (`w<context>:<id>`). The
        // realm travels with the id so the engine resolves
        // refs in the owning runtime.
        let (object_id, frame_id, world) = match params.get("objectId").and_then(Value::as_str) {
            Some(id) => {
                let (numeric, realm) = self.parse_object_id(session_key, id)?;
                (Some(numeric), realm.frame_id(), realm.world_key())
            }
            None => (None, None, None),
        };
        if node_id.is_none() && backend_node_id.is_none() && object_id.is_none() {
            return Err((
                INVALID_PARAMS,
                "exactly one of nodeId, backendNodeId or objectId is required".to_string(),
            ));
        }
        Ok((node_id, backend_node_id, object_id, frame_id, world))
    }

    /// Parse the three DOM-node id forms WITHOUT requiring
    /// exactly one (unlike `dom_ids`): `getPartialAXTree`
    /// takes none (the document root) or one. A malformed
    /// `objectId` is still `INVALID_PARAMS`.
    fn ax_ids(
        &self,
        params: &Value,
        session_key: &SessionKey,
    ) -> Result<
        (
            Option<u64>,
            Option<u64>,
            Option<JsObjectId>,
            Option<u64>,
            Option<String>,
        ),
        (i64, String),
    > {
        // M225 Low: a present-but-non-integer id is an error, not
        // absent. nodeId+backendNodeId together stay legal (drivers
        // send both); objectId combined with either is ambiguous.
        let strict_id = |key: &str| -> Result<Option<u64>, (i64, String)> {
            match params.get(key) {
                None => Ok(None),
                Some(v) => v.as_u64().map(Some).ok_or((
                    INVALID_PARAMS,
                    format!("{key} must be a non-negative integer"),
                )),
            }
        };
        let node_id = strict_id("nodeId")?;
        let backend_node_id = strict_id("backendNodeId")?;
        if params.get("objectId").is_some()
            && !params.get("objectId").unwrap().is_string()
        {
            return Err((INVALID_PARAMS, "objectId must be a string".to_string()));
        }
        // objectId+backendNodeId together stay legal too:
        // Puppeteer's uploadFile sends both (regression-proven).
        let (object_id, frame_id, world) = match params.get("objectId").and_then(Value::as_str) {
            Some(id) => {
                let (numeric, realm) = self.parse_object_id(session_key, id)?;
                (Some(numeric), realm.frame_id(), realm.world_key())
            }
            None => (None, None, None),
        };
        Ok((node_id, backend_node_id, object_id, frame_id, world))
    }

    /// The live protocol text requires `Accessibility.enable`
    /// before `getRootAXNode`, `getAXNodeAndAncestors` and
    /// `getChildAXNodes` (M153). Veyra's own error message;
    /// the code is the standard `INVALID_PARAMS`.
    fn require_ax_enabled(&self, session_key: &SessionKey) -> Result<(), (i64, String)> {
        let enabled = self
            .session(session_key)
            .map(|s| s.ax_enabled)
            .unwrap_or(false);
        if enabled {
            Ok(())
        } else {
            Err((
                INVALID_PARAMS,
                "Accessibility domain is not enabled: call Accessibility.enable first"
                    .to_string(),
            ))
        }
    }

    /// Parse a `depth` param (integer, or `default` when absent).
    fn dom_depth(params: &Value, default: i32) -> Result<i32, (i64, String)> {
        match params.get("depth") {
            None => Ok(default),
            Some(v) => v
                .as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .ok_or((INVALID_PARAMS, "depth must be an integer".to_string())),
        }
    }

    /// Handle one text message. Returns the outbound texts in
    /// order (usually one — the response; attach also emits the
    /// `executionContextCreated` event after the response).
    /// `None` means "send nothing" (never happens today; kept for
    /// future notifications that need no reply).
    /// Drain events that arrived while a command was running
    /// (the connection task was awaiting the actor, so the
    /// `select!` loop could not poll the broadcast channel).
    /// Used after `Target.createTarget` only (see
    /// `handle_message`): its `targetCreated` /
    /// `attachedToTarget` events must reach the client BEFORE
    /// the `createTarget` response, because Playwright reads its
    /// page map synchronously after the response. Other commands
    /// do not need it — their events (e.g. `loadEventFired`
    /// after `Page.navigate`) are documented to arrive after
    /// the response, and clients wait for them as events.
    fn drain_event_texts(
        &mut self,
        events_rx: &mut broadcast::Receiver<TargetEvent>,
    ) -> Vec<String> {
        let mut out = vec![];
        loop {
            match events_rx.try_recv() {
                Ok(event) => out.extend(self.event_texts(event)),
                // M204 H16: lagged = missed events; log +
                // controlled disconnect after this reply,
                // never a silent drop.
                Err(broadcast::error::TryRecvError::Lagged(skipped)) => {
                    self.note_lagged(skipped);
                    break;
                }
                Err(_) => break,
            }
        }
        out
    }

    /// Whether an outbound event text is a Target discovery
    /// event (`targetCreated`, `targetDestroyed`,
    /// `targetInfoChanged`) — the events a browser session
    /// needs a `sessionId`-tagged copy of (M148). No-op for
    /// texts that do not parse as a JSON object.
    fn is_target_discovery_event(text: &str) -> bool {
        match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(map)) => matches!(
                map.get("method").and_then(Value::as_str),
                Some(
                    "Target.targetCreated"
                        | "Target.targetDestroyed"
                        | "Target.targetInfoChanged"
                )
            ),
            _ => false,
        }
    }

    /// Add `"sessionId"` to an outbound event text (flat mode:
    /// a target session's events must carry the session id on
    /// the browser connection, or the client cannot route them
    /// to the session). No-op for texts that do not parse as a
    /// JSON object — and (M163 revised) for texts that already
    /// carry one: `event_texts` builds per-session texts
    /// (`for_session`) for every session on the target, and
    /// stamping them all with the dispatching session's id
    /// misroutes them (a `loadComplete` for an AX session
    /// would land on Playwright's session instead). Texts
    /// without an id (`CdpEvent::new` — `nodesUpdated`,
    /// console/exception on the default session) are stamped
    /// with the dispatching session's id, as before.
    fn with_session_id(text: &str, session_id: &str) -> String {
        match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(mut map)) => {
                if map.contains_key("sessionId") {
                    return text.to_string();
                }
                map.insert(
                    "sessionId".to_string(),
                    Value::String(session_id.to_string()),
                );
                Value::Object(map).to_string()
            }
            _ => text.to_string(),
        }
    }

    // M30: honour `returnByValue: true` for object results. When
    // the client asks for the value and the result is a
    // JSON-shaped object, serialize it (M23
    // `Engine::serialize_object`, via the same `EngineActor`
    // BiDi uses) and insert it as `"value"` on the
    // RemoteObject — the `objectId` stays, so the object
    // remains addressable. A non-serializable result
    // (function, DOM node, date, circular, getter-throws)
    // stays handle-only, honestly: no `value`, no error, no
    // fabricated value. Called AFTER the `subtype: "node"`
    // insertion (nodes never serialize, so the subtype is
    // never overwritten). Primitives are untouched — their
    // mapping already carries `value`/`unserializableValue`.
    // `returnByValue: false` (or absent) keeps the M21
    // handle-only form, byte-identical.
    /// M120: resolve a worker session to its (owning tab,
    /// worker) via the actor. `None` for a page session (the
    /// `is_worker` fast path avoids an actor round trip per
    /// page evaluate) or an unknown target. The actor is the
    /// authority — no local map, so a worker created before
    /// this client connected still resolves.
    async fn worker_target(&self, key: &SessionKey) -> Option<(u64, u64)> {
        let is_worker = match key {
            SessionKey::Browser => false,
            SessionKey::Default => self
                .default_session
                .as_ref()
                .map(|s| s.is_worker)
                .unwrap_or(false),
            SessionKey::Named(id) => self
                .sessions
                .get(id)
                .map(|s| s.is_worker)
                .unwrap_or(false),
        };
        if !is_worker {
            return None;
        }
        let target_id = self.session_target(key).ok().flatten()?;
        self.state
            .actor
            .resolve_worker_target(target_id)
            .await
            .flatten()
    }

    async fn maybe_add_return_value(
        &self,
        target_id: u64,
        world: Option<String>,
        object: &mut serde_json::Map<String, Value>,
        value: &JsValue,
        return_by_value: bool,
    ) {
        if !return_by_value {
            return;
        }
        let JsValue::Object(id) = value else {
            return;
        };
        let Some(serialized) = self
            .state
            .actor
            .serialize_object(target_id, *id, u32::MAX, world)
            .await
            .flatten()
        else {
            return;
        };
        if serialized.is_array() {
            object.insert("subtype".to_string(), json!("array"));
        }
        // M214: a tree containing BigInt has no JSON form —
        // handle-only (pre-M214 behaviour), never a lossy leaf.
        if let Some(json_value) = serialized.to_json() {
            object.insert("value".to_string(), json_value);
        }
    }

    /// M120: the worker analogue of `maybe_add_return_value`
    /// — serialize the object in the worker runtime.
    async fn maybe_add_return_value_worker(
        &self,
        tab_id: u64,
        worker_id: u64,
        object: &mut serde_json::Map<String, Value>,
        value: &JsValue,
        return_by_value: bool,
    ) {
        if !return_by_value {
            return;
        }
        let JsValue::Object(id) = value else {
            return;
        };
        let Some(serialized) = self
            .state
            .actor
            .serialize_object_worker(tab_id, worker_id, *id, u32::MAX)
            .await
            .flatten()
        else {
            return;
        };
        if serialized.is_array() {
            object.insert("subtype".to_string(), json!("array"));
        }
        // M214: a tree containing BigInt has no JSON form —
        // handle-only (pre-M214 behaviour), never a lossy leaf.
        if let Some(json_value) = serialized.to_json() {
            object.insert("value".to_string(), json_value);
        }
    }

    /// M179: the frame analogue of `maybe_add_return_value`.
    async fn maybe_add_return_value_frame(
        &self,
        frame_id: u64,
        world: Option<String>,
        object: &mut serde_json::Map<String, Value>,
        value: &JsValue,
        return_by_value: bool,
    ) {
        if !return_by_value {
            return;
        }
        let JsValue::Object(id) = value else {
            return;
        };
        let Some(serialized) = self
            .state
            .actor
            .serialize_object_frame_world(frame_id, world, *id, u32::MAX)
            .await
            .flatten()
        else {
            return;
        };
        if serialized.is_array() {
            object.insert("subtype".to_string(), json!("array"));
        }
        // M214: a tree containing BigInt has no JSON form —
        // handle-only (pre-M214 behaviour), never a lossy leaf.
        if let Some(json_value) = serialized.to_json() {
            object.insert("value".to_string(), json_value);
        }
    }

    /// Await `fut` while forwarding navigation milestones live
    /// (M44): while the engine runs a slow navigation, the
    /// `NavigationStarted` / `DomContentLoaded` milestones it
    /// broadcasts must reach the client BEFORE the navigate
    /// response — otherwise early DCL is useless (the whole
    /// point is the client learning DCL seconds before `load`).
    /// `tokio::select!` biased: the reply wins ties, so a
    /// final burst that arrives together with the reply is
    /// NOT forwarded live — it is drained AFTER the reply by
    /// the existing post-reply path.
    ///
    /// Returns `reply` (`None` when the sink died or the
    /// channel closed — caller treats it as shutdown, same as
    /// the navigate arm's existing `None` handling). The
    /// final-burst events (`InfoChanged` /
    /// `ContextsRecreated` / `LoadFired`) that arrive before
    /// the reply are NOT returned here: their texts go to the
    /// stashes (`pending_trio` for `LoadFired`, 5ms-delayed;
    /// `pending_prompt` for the other two, next iteration —
    /// see `stash_trio`), which the outer loop flushes
    /// strictly AFTER the response (M163 fix round — bundling
    /// them with the response made raw-WS clients miss
    /// `loadEventFired`: the response and the event arrive in
    /// one synchronous `ws` parse burst and a listener
    /// attached after the navigate promise resolves never runs
    /// between them). Rendering them here (rather than at flush
    /// time) is what arms `pending_ax_load` before the
    /// post-step, so `loadComplete` still rides the same
    /// command's batch.
    /// `NetworkEvents` ARE forwarded live (they describe
    /// fetches; no gate asserts they trail the response), and
    /// the two milestones are the whole point of the live
    /// path. Any other event (impossible mid-navigate —
    /// commands are serialized — but a stale one could be
    /// pending) is forwarded live. A stale trio event
    /// consumed here is no longer dropped on the navigate-Err
    /// path (the old `deferred` wart, documented in
    /// LOAD_LATENCY_EVALUATION.md §9): the stash survives the
    /// error and the outer loop flushes it after the error
    /// response, exactly as it would have had the event
    /// arrived via the outer loop.
    ///
    /// M50: a THIRD select arm reads the incoming WebSocket
    /// stream. The engine thread blocks inside the interception
    /// hook while a navigate awaits, and the decision that
    /// unblocks it arrives as a `Fetch.*` message — which
    /// nobody would read until the navigate returns. So Fetch
    /// answer actions (`continue/fulfill/fail/disable`) are
    /// dispatched INLINE here and answered immediately;
    /// anything else is buffered in `self.buffered` and
    /// replayed by `handle_message` after the navigate's
    /// response is built. Without this arm the first paused
    /// navigation would deadlock: the client waits for the
    /// navigate response, the engine waits for the decision,
    /// and the decision waits in the unread socket.
    /// CDP `Page.navigateToHistoryEntry` (M52) — and the shared
    /// body of the Tier 2 `Page.goBack` / `Page.goForward`
    /// arms, which resolve their entry id first and delegate
    /// here. Same live-event wait as `Page.navigate` / `Page.reload`
    /// (M44): the traversal's `NavigationStarted` /
    /// `DomContentLoaded` milestones reach the client while the
    /// load is still running, and the final burst trails the
    /// response. Any engine error (unknown entry id, failed
    /// refetch) is `-32602`, the `Page.navigate` convention.
    async fn navigate_to_history_entry(
        &mut self,
        target_id: u64,
        entry_id: u64,
        session_key: &SessionKey,
        events_rx: &mut broadcast::Receiver<TargetEvent>,
        sink: &mut SplitSink<WebSocketStream<PrependedStream>, Message>,
        stream: &mut SplitStream<WebSocketStream<PrependedStream>>,
    ) -> Result<(Value, Vec<String>), (i64, String)> {
        let actor = self.state.actor.clone();
        let reply = self
            .await_with_live_events(
                actor.navigate_to_history_entry(target_id, entry_id),
                events_rx,
                sink,
                stream,
            )
            .await;
        let reply = match reply {
            Some(reply) => reply,
            None => {
                return Err((
                    INVALID_REQUEST,
                    "DevTools server is shutting down".to_string(),
                ));
            }
        };
        match reply {
            Some(Ok(reply)) => {
                self.state.set_loader_id(target_id, reply.loader_id.clone());
                let mut extra = self.console_event_texts(session_key, &reply.console_new);
                // M96: console first, then the exception events.
                extra.extend(self.exception_event_texts(
                    session_key,
                    &reply.url,
                    &reply.script_errors_new,
                ));
                Ok((
                    json!({
                        "frameId": ServerState::frame_id(target_id),
                        "loaderId": reply.loader_id,
                    }),
                    extra,
                ))
            }
            Some(Err(message)) => Err((INVALID_PARAMS, message)),
            None => Err((
                INVALID_REQUEST,
                "DevTools server is shutting down".to_string(),
            )),
        }
    }

    /// Stash a final-burst (trio) event's texts (M163 fix round
    /// 2b — the trio SPLITS by urgency). `LoadFired` goes to
    /// `pending_trio`: its texts trail the response by 5ms, or a
    /// raw-WS client attaching its `loadEventFired` listener
    /// after the navigate promise resolves misses the event
    /// (`cdp-media-query`, §4.9). `InfoChanged` /
    /// `ContextsRecreated` go to `pending_prompt`, flushed in
    /// the next `select!` iteration with NO delay: Playwright
    /// replaces its world contexts on navigation and waits for
    /// the `executionContextDestroyed` / `Created` pair before
    /// any `evaluate` — delaying them 5ms (as fix round 2 did
    /// for the whole trio) breaks the immediate next command
    /// with `Execution context was destroyed`
    /// (`playwright-history-js`, `playwright-location-href`,
    /// `playwright-early-dcl` all failed twice on the round-2
    /// build). The asymmetry is principled, not ad hoc: context
    /// events are consumed by the client's persistent message
    /// handler, which runs DURING the burst, while
    /// `loadEventFired` is consumed by a listener attached in
    /// a microtask, which runs only AFTER the burst.
    fn stash_trio(&mut self, event: TargetEvent) {
        let prompt = !matches!(event, TargetEvent::LoadFired { .. });
        let texts = self.event_texts(event);
        if prompt {
            self.pending_prompt.extend(texts);
        } else {
            self.pending_trio.extend(texts);
        }
    }

    async fn await_with_live_events<T, F>(
        &mut self,
        fut: F,
        events_rx: &mut broadcast::Receiver<TargetEvent>,
        sink: &mut SplitSink<WebSocketStream<PrependedStream>, Message>,
        stream: &mut SplitStream<WebSocketStream<PrependedStream>>,
    ) -> Option<T>
    where
        F: std::future::Future<Output = T>,
    {
        // Async-fn futures are not `Unpin`: pin the future once
        // so the `select!` loop can poll it by mutable
        // reference round after round.
        let mut fut = Box::pin(fut);
        loop {
            tokio::select! {
                biased;
                reply = fut.as_mut() => {
                    // M163 revised: drain what the reply just
                    // beat. The engine sends the final burst
                    // (`InfoChanged` / `ContextsRecreated` /
                    // `LoadFired`) and completes the reply in
                    // one synchronous burst, so the biased
                    // select very often returns with the burst
                    // still pending in the channel — the trio
                    // would otherwise be forwarded live by the
                    // outer loop AFTER this response, and any
                    // `LoadFired` flag it sets would only be
                    // drained by the NEXT command's post-step
                    // (a `loadComplete` one command late, with
                    // the previous load's root). The burst is
                    // guaranteed present (it was sent before the
                    // reply was produced), so a non-blocking
                    // drain here is deterministic. M163 fix
                    // round: the drain renders the trio (which
                    // arms `pending_ax_load` for the post-step)
                    // but stashes the texts — `LoadFired` in
                    // `self.pending_trio` (5ms-delayed flush),
                    // the other two in `self.pending_prompt`
                    // (prompt flush); see `stash_trio`. None of
                    // them rides the response batch (bundling
                    // them made raw-WS clients miss
                    // `loadEventFired`).
                    // Anything else goes live as during the
                    // wait. `Lagged` breaks like the
                    // `select!` loop — missed events are not
                    // replayed.
                    loop {
                        match events_rx.try_recv() {
                            Ok(event
                            @ (TargetEvent::InfoChanged { .. }
                            | TargetEvent::ContextsRecreated { .. }
                            | TargetEvent::LoadFired { .. })) => {
                                self.stash_trio(event);
                            }
                            Ok(event) => {
                                let mut failed = false;
                                for out in self.event_texts(event) {
                                    if sink.send(Message::Text(out.into())).await.is_err() {
                                        failed = true;
                                        break;
                                    }
                                }
                                if failed {
                                    return None;
                                }
                            }
                            Err(broadcast::error::TryRecvError::Lagged(skipped)) => {
                                self.note_lagged(skipped);
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                    return Some(reply);
                }
                event = events_rx.recv() => {
                    match event {
                        Ok(event
                        @ (TargetEvent::InfoChanged { .. }
                        | TargetEvent::ContextsRecreated { .. }
                        | TargetEvent::LoadFired { .. })) => {
                            // Same split as the post-reply drain
                            // (see `stash_trio`).
                            self.stash_trio(event);
                        }
                        Ok(event) => {
                            for out in self.event_texts(event) {
                                if sink.send(Message::Text(out.into())).await.is_err() {
                                    return None;
                                }
                            }
                        }
                        // M204 H16: lagged mid-wait — the event
                        // stream is desynced; end the wait and
                        // disconnect after the reply.
                        Err(broadcast::error::RecvError::Lagged(skipped)) => {
                            self.note_lagged(skipped);
                            return None;
                        }
                        Err(broadcast::error::RecvError::Closed) => {
                            return None;
                        }
                    }
                }
                // M50: the incoming stream. Fetch answers are
                // dispatched inline (see `handle_buffered_message`);
                // everything else is buffered for replay after
                // the wait. A close / error / shutdown ends the
                // wait — the navigate's reply is then `None` and
                // the caller treats it as shutdown.
                msg = stream.next() => {
                    match msg {
                        Some(Ok(Message::Text(text))) => {
                            let text: String = text.as_str().to_string();
                            if !self.handle_buffered_message(&text, sink).await {
                                return None;
                            }
                        }
                        Some(Ok(Message::Binary(_))) => {}
                        Some(Ok(Message::Ping(payload))) => {
                            if sink.send(Message::Pong(payload)).await.is_err() {
                                return None;
                            }
                        }
                        Some(Ok(Message::Pong(_))) => {}
                        Some(Ok(Message::Close(_))) => {
                            return None;
                        }
                        Some(Ok(Message::Frame(_))) => {}
                        Some(Err(_)) | None => {
                            return None;
                        }
                    }
                }
            }
        }
    }

    /// One message that arrived while a navigate was awaiting
    /// (M50). A Fetch answer action (`continue/fulfill/fail/
    /// disable`) is dispatched INLINE — the engine thread is
    /// blocked in the hook waiting for exactly this — and its
    /// response is sent immediately. Anything else is buffered
    /// for replay after the navigate (`handle_message` drains
    /// `self.buffered`). Returns `false` when the sink died
    /// (the wait ends, same as the reply arm's `None` handling).
    async fn handle_buffered_message(
        &mut self,
        text: &str,
        sink: &mut SplitSink<WebSocketStream<PrependedStream>, Message>,
    ) -> bool {
        // Parse; anything unparseable, or any non-Fetch method,
        // is buffered — it is re-dispatched (and its parse error
        // produced) after the navigate, in order.
        let value: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(_) => {
                self.buffered.push(text.to_string());
                return true;
            }
        };
        let req: CdpRequest = match serde_json::from_value(value) {
            Ok(r) => r,
            Err(_) => {
                self.buffered.push(text.to_string());
                return true;
            }
        };
        let method = match req.method.as_deref() {
            Some(m) => m.to_string(),
            None => {
                self.buffered.push(text.to_string());
                return true;
            }
        };
        if !matches!(
            method.as_str(),
            "Fetch.continueRequest"
                | "Fetch.fulfillRequest"
                | "Fetch.failRequest"
                | "Fetch.continueWithAuth"
                | "Fetch.disable"
        ) {
            self.buffered.push(text.to_string());
            return true;
        }
        // Resolve the session; an unknown session is an immediate
        // error response, not a buffer (there is no session to
        // replay it into).
        let id = req.id.clone().unwrap_or(Value::Null);
        let session_id = req.session_id.clone();
        let session_key = match self.resolve_session(&req) {
            Ok(key) => key,
            Err(msg) => {
                let resp = match &session_id {
                    Some(sid) => CdpResponse::error_for_session(id, sid, INVALID_PARAMS, msg),
                    None => CdpResponse::error(id, INVALID_PARAMS, msg),
                };
                return sink
                    .send(Message::Text(resp.to_text().into()))
                    .await
                    .is_ok();
            }
        };
        let outcome = self.dispatch_fetch_action(&method, &req.params, &session_key);
        let resp = match outcome {
            Ok(result) => match &session_id {
                Some(sid) => CdpResponse::result_for_session(id, sid, result),
                None => CdpResponse::result(id, result),
            },
            Err((code, message)) => match &session_id {
                Some(sid) => CdpResponse::error_for_session(id, sid, code, message),
                None => CdpResponse::error(id, code, message),
            },
        };
        sink.send(Message::Text(resp.to_text().into()))
            .await
            .is_ok()
    }

    async fn handle_message(
        &mut self,
        text: &str,
        events_rx: &mut broadcast::Receiver<TargetEvent>,
        sink: &mut SplitSink<WebSocketStream<PrependedStream>, Message>,
        stream: &mut SplitStream<WebSocketStream<PrependedStream>>,
    ) -> Option<Vec<String>> {
        let value: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(_) => {
                return Some(vec![
                    CdpResponse::error(Value::Null, PARSE_ERROR, "Parse error").to_text(),
                ]);
            }
        };
        let req: CdpRequest = match serde_json::from_value(value) {
            Ok(r) => r,
            Err(_) => {
                return Some(vec![
                    CdpResponse::error(Value::Null, INVALID_REQUEST, "Invalid Request")
                        .to_text(),
                ]);
            }
        };
        let id = req.id.clone().unwrap_or(Value::Null);
        let method = match req.method.as_deref() {
            Some(m) => m.to_string(),
            None => {
                return Some(vec![
                    CdpResponse::error(id, INVALID_REQUEST, "Invalid Request: missing method")
                        .to_text(),
                ]);
            }
        };
        // M225 Low: params, when present, must be an object.
        if !req.params.is_null() && !req.params.is_object() {
            return Some(vec![CdpResponse::error(
                id,
                INVALID_PARAMS,
                "params must be an object",
            )
            .to_text()]);
        }
        let session_id = req.session_id.clone();
        let session_key = match self.resolve_session(&req) {
            Ok(key) => key,
            Err(msg) => {
                return Some(vec![match &session_id {
                    Some(sid) => {
                        CdpResponse::error_for_session(id, sid, INVALID_PARAMS, msg).to_text()
                    }
                    None => CdpResponse::error(id, INVALID_PARAMS, msg).to_text(),
                }]);
            }
        };
        let mut out = vec![];
        match self
            .dispatch(&method, &req.params, session_key.clone(), events_rx, sink, stream)
            .await
        {
            Ok((result, mut extra)) => {
                // M163 D3: the post-command `nodesUpdated`
                // step — after ANY command returns, ask the
                // actor whether the DOM mutated since the last
                // drain; a rebuild + diff rides this command's
                // `extra` vec, after its response. It
                // short-circuits (no actor call) for sessions
                // with no AX state, so non-AX commands pay
                // nothing.
                extra.extend(self.ax_nodes_updated(&session_key).await);
                // M163 revised: `loadComplete` rides the same
                // batch, after `loadEventFired` (which the
                // dispatch already put in `extra`).
                extra.extend(self.ax_load_complete().await);
                // `Target.createTarget` and
                // `Target.disposeBrowserContext` are the two
                // commands whose events must precede their
                // response: Playwright's `doCreateNewPage`
                // reads its page map synchronously after the
                // response resolves, and the page only exists
                // once `attachedToTarget` has been processed;
                // symmetrically, `context.close()` reads its
                // page state synchronously after the dispose
                // response resolves, and a page is only marked
                // closed once `detachedFromTarget` has been
                // processed. Chrome sends the destruction
                // events before the dispose response; we drain
                // the events the actor broadcast while the
                // command ran and put them first. (The drain
                // can also carry unrelated pending events —
                // e.g. a `LoadFired` from an earlier navigate
                // on another target — which the client would
                // receive imminently anyway; a `LoadFired`
                // still arrives after ITS navigate response,
                // so the documented ordering holds.)
                if method == "Target.createTarget" || method == "Target.disposeBrowserContext" {
                    out.extend(self.drain_event_texts(events_rx));
                }
                let response = match &session_id {
                    Some(sid) => CdpResponse::result_for_session(id, sid, result),
                    None => CdpResponse::result(id, result),
                };
                out.push(response.to_text());
                // Extra events belong to the session the command
                // ran in: in flat mode they must carry the
                // sessionId on the browser connection, or the
                // client cannot route them to the session. (This
                // was the Playwright `evaluate` hang: the utility
                // world's `executionContextCreated` arrived
                // without one and Playwright never saw it.)
                match &session_id {
                    Some(sid) => {
                        out.extend(extra.iter().map(|t| Self::with_session_id(t, sid)))
                    }
                    None => out.extend(extra),
                }
            }
            Err((code, message)) => {
                let response = match &session_id {
                    Some(sid) => CdpResponse::error_for_session(id, sid, code, message),
                    None => CdpResponse::error(id, code, message),
                };
                out.push(response.to_text());
            }
        }
        // M50: replay messages that arrived while a navigate was
        // awaiting (buffered by `await_with_live_events`): each
        // is re-dispatched in order; a replayed navigate waits
        // again (its own arrivals buffer the same way, and the
        // recursive call drains them). The replay's responses
        // trail the navigate response.
        let buffered = std::mem::take(&mut self.buffered);
        for text in buffered {
            // Boxed: `handle_message` recurses here, and an
            // async fn that calls itself needs the recursion
            // boxed (else the future is infinitely sized).
            if let Some(texts) =
                Box::pin(self.handle_message(&text, events_rx, sink, stream)).await
            {
                out.extend(texts);
            }
        }
        Some(out)
    }

    /// Dispatch one method. The second element of `Ok` is extra
    /// outbound texts to send after the response (events the
    /// command itself produces, e.g. `executionContextCreated`
    /// after `attachToTarget`, `consoleAPICalled` after
    /// `evaluate`).
    ///
    /// F0c (progressive capture): every method is logged, and a
    /// method is implemented ONLY when the handshake log proves a
    /// real client needs it — the log is the authority, the plan's
    /// domain list is the floor. The first wall was
    /// `Target.getBrowserContexts` (puppeteer `connect()` throws
    /// without it), so it is answered here with the real value:
    /// the default context, plus any context created by
    /// `Target.createBrowserContext` (M40).
    async fn dispatch(
        &mut self,
        method: &str,
        params: &Value,
        session_key: SessionKey,
        events_rx: &mut broadcast::Receiver<TargetEvent>,
        sink: &mut SplitSink<WebSocketStream<PrependedStream>, Message>,
        stream: &mut SplitStream<WebSocketStream<PrependedStream>>,
    ) -> Result<(Value, Vec<String>), (i64, String)> {
        match method {
            // `Target.getBrowserContexts` (M42): the engine is
            // the single source of truth — `"default"` first,
            // then in creation order.
            "Target.getBrowserContexts" => match self.state.actor.list_browser_contexts().await {
                Some(ids) => Ok((json!({ "browserContextIds": ids }), vec![])),
                None => Err((
                    INVALID_REQUEST,
                    "DevTools server is shutting down".to_string(),
                )),
            },
            // `Target.createBrowserContext` (M42): mint a context
            // id (`ctx-N`) in the engine — the context gets its
            // own cookie jar + HTTP cache there. M204 M14:
            // `disposeOnDetach: false` is refused honestly —
            // Veyra always disposes a context with its tabs and
            // cannot keep one alive past detach.
            // `proxyServer` is an honest error (no proxy support
            // in Veyra); `proxyBypassList` without `proxyServer`
            // is ignored.
            "Target.createBrowserContext" => {
                match params.get("disposeOnDetach") {
                    None | Some(Value::Bool(true)) => {}
                    Some(Value::Bool(false)) => {
                        return Err((
                            INVALID_PARAMS,
                            "disposeOnDetach: false is not supported".to_string(),
                        ));
                    }
                    Some(_) => {
                        return Err((
                            INVALID_PARAMS,
                            "disposeOnDetach must be a boolean".to_string(),
                        ));
                    }
                }
                let _ = params.get("proxyBypassList");
                if let Some(proxy) = params.get("proxyServer").and_then(Value::as_str) {
                    if !proxy.is_empty() {
                        return Err((
                            INVALID_PARAMS,
                            "proxyServer is not supported".to_string(),
                        ));
                    }
                }
                // M273: opt-in extension param; unknown = error.
                let mode = match params.get("veyraRenderingMode") {
                    None => veyra_engine_api::RenderingMode::Normal,
                    Some(Value::String(m)) => match veyra_engine_api::RenderingMode::parse(m) {
                        Ok(mode) => mode,
                        Err(e) => return Err((INVALID_PARAMS, e)),
                    },
                    Some(_) => return Err((INVALID_PARAMS, "veyraRenderingMode must be a string".to_string())),
                };
                match self.state.actor.create_browser_context_with_mode(mode).await {
                    Some(id) => Ok((json!({ "browserContextId": id }), vec![])),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // `Target.disposeBrowserContext` (M42): close every
            // target in the context, forget the id, drop its jar
            // + cache — all in the engine. An unknown id — or
            // the default context — is an honest error. When a
            // tab cannot be closed (the engine refuses to close
            // the last tab), the context stays listed and the
            // call errors: the context still has targets.
            "Target.disposeBrowserContext" => {
                let context_id = params
                    .get("browserContextId")
                    .and_then(Value::as_str)
                    .ok_or((
                        INVALID_PARAMS,
                        "browserContextId must be a string".to_string(),
                    ))?;
                match self
                    .state
                    .actor
                    .dispose_browser_context(context_id.to_string())
                    .await
                {
                    Some(Ok(_closed)) => Ok((json!({}), vec![])),
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Controls `Target.targetCreated` / `targetDestroyed` /
            // `targetInfoChanged` events on this connection (F1).
            "Target.setDiscoverTargets" => {
                // M225 Low: validate types instead of silently
                // coercing; filter entries must be {type?,exclude?}.
                match params.get("discover") {
                    None => self.discover = false,
                    Some(Value::Bool(b)) => self.discover = *b,
                    Some(_) => {
                        return Err((INVALID_PARAMS, "discover must be a boolean".to_string()))
                    }
                }
                if let Some(filter) = params.get("filter") {
                    let entries = filter.as_array().ok_or((
                        INVALID_PARAMS,
                        "filter must be an array".to_string(),
                    ))?;
                    for e in entries {
                        let obj = e.as_object().ok_or((
                            INVALID_PARAMS,
                            "filter entries must be objects".to_string(),
                        ))?;
                        if let Some(t) = obj.get("type") {
                            if !t.is_string() {
                                return Err((INVALID_PARAMS, "filter type must be a string".to_string()));
                            }
                        }
                        if let Some(x) = obj.get("exclude") {
                            if !x.is_boolean() {
                                return Err((INVALID_PARAMS, "filter exclude must be a boolean".to_string()));
                            }
                        }
                    }
                }
                Ok((json!({}), vec![]))
            }
            // Flat mode (F1): the client drives targets over this
            // connection with `sessionId`s instead of opening a
            // WebSocket per target. When enabled, every existing
            // page target is attached at once and every target
            // created later auto-attaches (see `event_texts`).
            "Target.setAutoAttach" => {
                let auto_attach = params
                    .get("autoAttach")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                // `waitForDebuggerOnStart` is ACCEPTED but never
                // actually pauses the target: Veyra has no debugger
                // pause, scripts run synchronously at load, and
                // the target is running from the moment it is
                // attached. `Runtime.runIfWaitingForDebugger`
                // (below) therefore returns `{}` vacuously — the
                // postcondition "the target is running" holds.
                // Refusing the flag would break every puppeteer
                // connect (it always sends `true`); silently
                // ignoring it while claiming a pause would be the
                // lie. This is recorded in DEVTOOLS_EVALUATION.md.
                if let Some(v) = params.get("waitForDebuggerOnStart") {
                    if v.as_bool().is_none() {
                        return Err((
                            INVALID_PARAMS,
                            "waitForDebuggerOnStart must be a boolean".to_string(),
                        ));
                    }
                }
                // M204 M14: `flatten: false` is refused honestly
                // — sessions on this connection always route by
                // `sessionId` (flatten:true semantics); the
                // non-flat alternative is the per-target
                // WebSocket (`/devtools/page/{id}`). Absent is
                // accepted (older clients rely on the sessionId
                // in the response); Playwright/Puppeteer send
                // flatten:true.
                match params.get("flatten") {
                    None | Some(Value::Bool(true)) => {}
                    Some(Value::Bool(false)) => {
                        return Err((
                            INVALID_PARAMS,
                            "flatten: false is not supported; use the per-target WebSocket"
                                .to_string(),
                        ));
                    }
                    Some(_) => {
                        return Err((
                            INVALID_PARAMS,
                            "flatten must be a boolean".to_string(),
                        ));
                    }
                }
                self.auto_attach = auto_attach;
                let mut extra = vec![];
                if auto_attach {
                    if let Some(targets) = self.state.actor.list_targets().await {
                        for target in targets {
                            // M120: worker targets attach too
                            // (Playwright's `attachedToTarget`
                            // handler initializes them as workers).
                            if target.kind != "page" && target.kind != "worker" {
                                continue;
                            }
                            let target_id: u64 =
                                target.target_id.parse().unwrap_or(0);
                            // Idempotent: `setAutoAttach` is sent
                            // more than once per connection
                            // (puppeteer sends it three times
                            // during connect + newPage + close),
                            // and a target must never get a second
                            // session on the same connection.
                            if self
                                .sessions
                                .values()
                                .any(|s| s.target_id == Some(target_id))
                            {
                                continue;
                            }
                            let (session_id, mut texts) =
                                self.attach_session(target_id, &target);
                            let mut attached = target.clone();
                            attached.attached = true;
                            let mut all = vec![CdpEvent::new(
                                "Target.attachedToTarget",
                                json!({
                                    "sessionId": session_id,
                                    "targetInfo": attached,
                                    "waitingForDebugger": false,
                                }),
                            )
                            .to_text()];
                            all.append(&mut texts);
                            extra.append(&mut all);
                        }
                    }
                }
                Ok((json!({}), extra))
            }
            // Vacuous success: no target is ever paused waiting
            // for the debugger (see `setAutoAttach` above), so
            // there is nothing to resume — the target is already
            // running, which is exactly this command's
            // postcondition.
            "Runtime.runIfWaitingForDebugger" => Ok((json!({}), vec![])),
            // Create a tab (F1); navigate to `params.url` when
            // given. `browserContextId` (M40) tags the new tab
            // with a created context; an unknown id is an honest
            // error — the check lives in the engine (the single
            // choke point, M42), not in this server. The
            // `Target.targetCreated` event (and, with auto-attach
            // on, the `attachedToTarget` event) arrives through
            // the broadcast channel — see `event_texts`.
            "Target.createTarget" => {
                let url = params
                    .get("url")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let context_id = params
                    .get("browserContextId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                // M192: Playwright 1.66 background page.
                let background = params
                    .get("background")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                match self
                    .state
                    .actor
                    .create_target(url, context_id, background)
                    .await
                {
                    Some(Ok(info)) => Ok((json!({ "targetId": info.target_id }), vec![])),
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Browser domain (F1). All values are real — see
            // `VersionInfo::to_get_version_result` (no V8/WebKit).
            "Browser.getVersion" => match self.state.actor.get_version().await {
                Some(version) => Ok((version.to_get_version_result(), vec![])),
                None => Err((
                    INVALID_REQUEST,
                    "DevTools server is shutting down".to_string(),
                )),
            },
            // Browser + Target `getTargets`: the browser target
            // first, then one entry per real page target. `attached`
            // is per-connection (whether THIS connection has a
            // session on the target), like Chrome.
            "Browser.getTargets" | "Target.getTargets" => {
                match self.state.actor.list_targets().await {
                    Some(targets) => {
                        let mut infos = vec![TargetInfo {
                            target_id: self.state.browser_id.clone(),
                            kind: "browser".to_string(),
                            title: String::new(),
                            url: String::new(),
                            // M148: the browser entry is attached
                            // iff a browser-level session exists
                            // on this connection (mirrors the page
                            // entries' live-session check below).
                            attached: self
                                .sessions
                                .values()
                                .any(|s| s.target_id.is_none()),
                            browser_context_id: None,
                            opener_id: None,
                            opener_context_id: None,
                        }];
                        for target in targets {
                            let mut info = target;
                            if let Ok(id) = info.target_id.parse::<u64>() {
                                info.attached = self
                                    .sessions
                                    .values()
                                    .any(|s| s.target_id == Some(id));
                            }
                            infos.push(info);
                        }
                        Ok((json!({ "targetInfos": infos }), vec![]))
                    }
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Graceful shutdown (F1): signal the watch channel;
            // the response is sent BEFORE the listener stops and
            // the connections close, so the client sees a normal
            // `{}` result and then the socket closing. The engine
            // thread exits when the last actor clone drops.
            // `send_replace`: a connection is live here so a
            // receiver exists, but unconditional store is the
            // same signal everywhere in this file.
            "Browser.close" => {
                self.state.shutdown_tx.send_replace(true);
                Ok((json!({}), vec![]))
            }
            // `Target.getTargetInfo` (F1 — log-driven:
            // Playwright's `connectOverCDP` calls it with NO
            // `targetId`). Chrome's behaviour, matched here: a
            // missing `targetId` means "the target this session
            // is attached to" (the browser target for a
            // browser-level message, the page target for a target
            // session). The info returned is always real.
            "Target.getTargetInfo" => {
                let target_id = match params.get("targetId").and_then(Value::as_str) {
                    Some(id) => id.to_string(),
                    None => match self.session_target(&session_key)? {
                        Some(id) => id.to_string(),
                        None => self.state.browser_id.clone(),
                    },
                };
                if target_id == self.state.browser_id {
                    return Ok((
                        json!({ "targetInfo": TargetInfo {
                            target_id: target_id.clone(),
                            kind: "browser".to_string(),
                            title: String::new(),
                            url: String::new(),
                            attached: false,
                            browser_context_id: None,
                            opener_id: None,
                            opener_context_id: None,
                        } }),
                        vec![],
                    ));
                }
                let target_id: u64 = target_id
                    .parse()
                    .map_err(|_| (INVALID_PARAMS, "invalid targetId".to_string()))?;
                match self.state.actor.get_target(target_id).await {
                    Some(Some(info)) => Ok((json!({ "targetInfo": info }), vec![])),
                    Some(None) => Err((
                        INVALID_PARAMS,
                        format!("No target with given id: {target_id}"),
                    )),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // `Browser.setDownloadBehavior` (M204 M14): Veyra
            // has NO downloads at all, so `deny`/`default` are
            // the truthful behaviors. `allow`/`allowAndName`
            // are NOT honored (nothing can download, no
            // download events exist) but are still accepted:
            // Playwright's `connectOverCDP` sends
            // `allowAndName` during connect and refusing it
            // breaks the whole connection — a recorded
            // deviation, not a silent claim. Unknown behavior
            // values and wrong types error honestly.
            "Browser.setDownloadBehavior" => {
                match params.get("behavior").and_then(Value::as_str) {
                    Some("deny" | "default" | "allow" | "allowAndName") => {}
                    Some(other) => {
                        return Err((
                            INVALID_PARAMS,
                            format!("unknown download behavior {other}"),
                        ));
                    }
                    None => {
                        return Err((
                            INVALID_PARAMS,
                            "behavior must be a string".to_string(),
                        ));
                    }
                }
                if let Some(v) = params.get("eventsEnabled") {
                    if v.as_bool().is_none() {
                        return Err((
                            INVALID_PARAMS,
                            "eventsEnabled must be a boolean".to_string(),
                        ));
                    }
                }
                Ok((json!({}), vec![]))
            }
            // `Browser.grantPermissions` (M203 A200-H6):
            // Playwright `context.grantPermissions(...)` —
            // real grants into the engine's per-context
            // permission store (clipboard-read cross-origin
            // reads check it). `origin` absent = all origins.
            "Browser.grantPermissions" => {
                let context_id = params
                    .get("browserContextId")
                    .and_then(Value::as_str)
                    .unwrap_or("default")
                    .to_string();
                let origin = params
                    .get("origin")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let permissions: Vec<String> = params
                    .get("permissions")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                match self
                    .state
                    .actor
                    .grant_permissions(context_id, origin, permissions)
                    .await
                {
                    Some(Ok(())) => Ok((json!({}), vec![])),
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // `Browser.resetPermissions` (M203): Playwright
            // `context.clearPermissions()`.
            "Browser.resetPermissions" => {
                let context_id = params
                    .get("browserContextId")
                    .and_then(Value::as_str)
                    .unwrap_or("default")
                    .to_string();
                match self.state.actor.reset_permissions(context_id).await {
                    Some(Ok(())) => Ok((json!({}), vec![])),
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // `Target.attachToBrowserTarget` (M148): attaches to
            // the browser target, flat-session mode only (the
            // protocol text says so: no parameters, returns
            // `sessionId`). Same machinery as the browser branch
            // of `attachToTarget` below — a browser-level session
            // with no target and no execution context, so no
            // event is emitted. This is what Playwright's
            // `browser.newBrowserCDPSession()` sends, and what
            // `context.newCDPSession(page)` needs first: the root
            // session is created lazily via `createBrowserSession`,
            // which sends this method (Playwright 1.65.0
            // `coreBundle.js`). Unknown params are ignored,
            // following the `flatten` precedent.
            "Target.attachToBrowserTarget" => {
                let session_id = self.new_session(None);
                Ok((json!({ "sessionId": session_id }), vec![]))
            }
            // Attach a session to a target (F1). `params.targetId`
            // is required. The browser target attaches as a
            // browser-level session (no execution context — there
            // is no document on the browser target, so no
            // `executionContextCreated` event for it). A page
            // target gets an `executionContextCreated` AFTER the
            // response (the `extra` texts are sent after it).
            "Target.attachToTarget" => {
                let target_id = params
                    .get("targetId")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "missing targetId".to_string()))?;
                // M204 M14: `flatten: false` refused (see
                // `setAutoAttach`).
                match params.get("flatten") {
                    None | Some(Value::Bool(true)) => {}
                    Some(Value::Bool(false)) => {
                        return Err((
                            INVALID_PARAMS,
                            "flatten: false is not supported; use the per-target WebSocket"
                                .to_string(),
                        ));
                    }
                    Some(_) => {
                        return Err((
                            INVALID_PARAMS,
                            "flatten must be a boolean".to_string(),
                        ));
                    }
                }
                if target_id == self.state.browser_id {
                    // A browser session has no target and no
                    // execution context — no event is emitted.
                    let session_id = self.new_session(None);
                    return Ok((json!({ "sessionId": session_id }), vec![]));
                }
                let target_id: u64 = target_id
                    .parse()
                    .map_err(|_| (INVALID_PARAMS, "invalid targetId".to_string()))?;
                match self.state.actor.get_target(target_id).await {
                    Some(Some(info)) => {
                        let (session_id, texts) = self.attach_session(target_id, &info);
                        Ok((json!({ "sessionId": session_id }), texts))
                    }
                    Some(None) => Err((
                        INVALID_PARAMS,
                        format!("No target with given id: {target_id}"),
                    )),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Detach a session (F1). The `executionContextDestroyed`
            // for that context is sent after the response — except
            // for a browser session (M148): it never had a context
            // created (its attach emits no
            // `executionContextCreated`), so detaching it must not
            // emit a bogus destroyed event for a context id that
            // was never announced.
            "Target.detachFromTarget" => {
                let session_id = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "missing sessionId".to_string()))?;
                match self.detach_session(session_id) {
                    Some((target_id, context_id)) => {
                        // M201 H14: prune the detached
                        // session's init scripts.
                        let _ = self
                            .state
                            .actor
                            .remove_init_scripts_of_session(format!("cdp-{session_id}"))
                            .await;
                        let mut extra = vec![];
                        if target_id.is_some() {
                            extra.push(
                                CdpEvent::new(
                                    "Runtime.executionContextDestroyed",
                                    json!({ "executionContextId": context_id }),
                                )
                                .to_text(),
                            );
                        }
                        Ok((json!({}), extra))
                    }
                    None => Err((
                        INVALID_PARAMS,
                        format!("Unknown session id: {session_id}"),
                    )),
                }
            }
            // Close a target (F1). The `targetDestroyed` event
            // arrives through the broadcast channel and cleans up
            // this connection's sessions on it (see `event_texts`).
            "Target.closeTarget" => {
                let target_id = params
                    .get("targetId")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "missing targetId".to_string()))?;
                if target_id == self.state.browser_id {
                    return Err((
                        INVALID_PARAMS,
                        "cannot close the browser target".to_string(),
                    ));
                }
                let target_id: u64 = target_id
                    .parse()
                    .map_err(|_| (INVALID_PARAMS, "invalid targetId".to_string()))?;
                match self.state.actor.close_target(target_id).await {
                    Some(success) => Ok((json!({ "success": success }), vec![])),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Page domain (F2). `enable`/`disable` only record
            // the client's interest on this session: events go to
            // sessions that enabled Page (see `event_texts`).
            "Page.enable" => {
                let target_id = self.require_target(&session_key)?;
                let was_enabled = self
                    .session(&session_key)
                    .map(|s| s.page_enabled)
                    .unwrap_or(false);
                if let Some(session) = self.session_mut(&session_key) {
                    session.page_enabled = true;
                }
                // M179: replay frameAttached for child frames
                // that already exist (created before this
                // session enabled Page), on the false->true
                // transition only.
                let mut texts = vec![];
                if !was_enabled {
                    let frames = self
                        .state
                        .actor
                        .get_frames(target_id)
                        .await
                        .unwrap_or_default();
                    let session_id = match &session_key {
                        SessionKey::Named(id) => Some(id.clone()),
                        _ => None,
                    };
                    for frame in &frames {
                        let parent_id = if frame.parent_frame_id == 0 {
                            ServerState::frame_id(target_id)
                        } else {
                            frame.parent_frame_id.to_string()
                        };
                        let params = json!({
                            "frameId": frame.frame_id.to_string(),
                            "parentFrameId": parent_id,
                        });
                        let event = match &session_id {
                            Some(sid) => {
                                CdpEvent::for_session("Page.frameAttached", sid, params)
                            }
                            None => CdpEvent::new("Page.frameAttached", params),
                        };
                        texts.push(event.to_text());
                        // Mint + announce the frame context if
                        // this session has not seen it.
                        let context_id = match self.session_mut(&session_key) {
                            Some(session) => {
                                let known =
                                    session.frame_contexts.contains_key(&frame.frame_id);
                                let id = *session
                                    .frame_contexts
                                    .entry(frame.frame_id)
                                    .or_insert_with(|| {
                                        next_context_id()
                                    });
                                if known {
                                    None
                                } else {
                                    Some(id)
                                }
                            }
                            None => None,
                        };
                        if let Some(context_id) = context_id {
                            let params = json!({
                                "context": {
                                    "id": context_id,
                                    "origin": origin_of(&frame.url),
                                    "name": "",
                                    "auxData": {
                                        "isDefault": true,
                                        "type": "default",
                                        "frameId": frame.frame_id.to_string(),
                                    },
                                },
                            });
                            let event = match &session_id {
                                Some(sid) => CdpEvent::for_session(
                                    "Runtime.executionContextCreated",
                                    sid,
                                    params,
                                ),
                                None => {
                                    CdpEvent::new("Runtime.executionContextCreated", params)
                                }
                            };
                            texts.push(event.to_text());
                        }
                    }
                }
                Ok((json!({}), texts))
            }
            "Page.disable" => {
                self.require_target(&session_key)?;
                if let Some(session) = self.session_mut(&session_key) {
                    session.page_enabled = false;
                }
                Ok((json!({}), vec![]))
            }
            // M214: file-chooser interception toggle.
            "Page.setInterceptFileChooserDialog" => {
                self.require_target(&session_key)?;
                let enabled = params
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if let Some(session) = self.session_mut(&session_key) {
                    session.intercept_file_chooser = enabled;
                }
                Ok((json!({}), vec![]))
            }
            // M226: `Page.handleFileChooser {action, files}` —
            // accept sets files, cancel sets empty (fires the
            // input `cancel` event / picker AbortError).
            "Page.handleFileChooser" => {
                let target_id = self.require_target(&session_key)?;
                let action = params.get("action").and_then(Value::as_str).unwrap_or("");
                let pending = self.session_mut(&session_key).and_then(|s| s.pending_file_chooser.take());
                let Some((frame_id, backend_node_id)) = pending else {
                    return Err((INVALID_REQUEST, "no file chooser is open".to_string()));
                };
                let paths: Vec<String> = if action == "cancel" { Vec::new() } else {
                    params.get("files").and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                        .unwrap_or_default()
                };
                let files = crate::actor::read_selected_files(&paths)
                    .map_err(|m| (INVALID_PARAMS, m))?;
                match self.state.actor.dom_set_file_input_files(
                    target_id, frame_id, None, None, Some(backend_node_id), None, files).await {
                    Some(Ok(())) => Ok((json!({}), vec![])),
                    Some(Err(m)) => Err((INVALID_PARAMS, m)),
                    None => Err((INVALID_REQUEST, "DevTools server is shutting down".to_string())),
                }
            }
            // Whether `Page.lifecycleEvent` is emitted for this
            // session (the 'load' one is real — see `event_texts`;
            // 'init' and 'DOMContentLoaded' are emitted with it,
            // because the document really passed through those
            // milestones inside the one synchronous load).
            "Page.setLifecycleEventsEnabled" => {
                self.require_target(&session_key)?;
                let enabled = params
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if let Some(session) = self.session_mut(&session_key) {
                    session.lifecycle_enabled = enabled;
                }
                Ok((json!({}), vec![]))
            }
            // M179: the real frame tree — the main frame plus
            // every live child frame, nested by parent. The
            // main frame id is stable across navigations of
            // the same target; child frame ids are the engine
            // frame ids.
            "Page.getFrameTree" => {
                let target_id = self.require_target(&session_key)?;
                match self.state.actor.get_target(target_id).await {
                    Some(Some(info)) => {
                        let loader_id = self.state.loader_id_for(target_id);
                        let security_origin = {
                            let origin = origin_of(&info.url);
                            if origin.is_empty() {
                                "://".to_string()
                            } else {
                                origin
                            }
                        };
                        let frames = self
                            .state
                            .actor
                            .get_frames(target_id)
                            .await
                            .unwrap_or_default();
                        fn frame_tree(
                            frames: &[veyra_engine_api::FrameInfo],
                            parent_frame_id: u64,
                            loader_id: &str,
                        ) -> Vec<Value> {
                            frames
                                .iter()
                                .filter(|f| f.parent_frame_id == parent_frame_id)
                                .map(|f| {
                                    json!({
                                        "frame": {
                                            "id": f.frame_id.to_string(),
                                            "parentId": if parent_frame_id == 0 {
                                                Value::Null
                                            } else {
                                                json!(parent_frame_id.to_string())
                                            },
                                            "loaderId": loader_id,
                                            "url": f.url,
                                            "name": f.name,
                                            "securityOrigin": origin_of(&f.url),
                                            "mimeType": "text/html",
                                        },
                                        "childFrames": frame_tree(frames, f.frame_id, loader_id),
                                    })
                                })
                                .collect()
                        }
                        // parentId of a top-level child is the
                        // main frame id (the target id string),
                        // not null — patch it in after building.
                        let mut child_frames = frame_tree(&frames, 0, &loader_id);
                        for child in &mut child_frames {
                            if let Some(frame) =
                                child.get_mut("frame").and_then(Value::as_object_mut)
                            {
                                frame.insert(
                                    "parentId".to_string(),
                                    json!(ServerState::frame_id(target_id)),
                                );
                            }
                        }
                        Ok((
                            json!({
                                "frameTree": {
                                    "frame": {
                                        "id": ServerState::frame_id(target_id),
                                        "loaderId": loader_id,
                                        "url": info.url,
                                        "name": "",
                                        "securityOrigin": security_origin,
                                        "mimeType": "text/html",
                                    },
                                    "childFrames": child_frames,
                                },
                            }),
                            vec![],
                        ))
                    }
                    Some(None) => Err((
                        INVALID_PARAMS,
                        format!("No target with given id: {target_id}"),
                    )),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Navigate (F2). The actor switches the active tab,
            // loads synchronously, and broadcasts `InfoChanged` +
            // `LoadFired` before replying — so `loadEventFired`
            // reaches the client AFTER this command's response
            // (honest ordering for a synchronous engine). M44:
            // the wait is `await_with_live_events`, so the
            // `NavigationStarted` / `DomContentLoaded` milestones
            // the engine broadcasts mid-navigation reach the
            // client while the load is still running; the final
            // burst (`InfoChanged` / `ContextsRecreated` /
            // `LoadFired`) is stashed in `pending_trio`
            // (`LoadFired`, 5ms-delayed flush) /
            // `pending_prompt` (the other two, prompt flush)
            // and flushed by the outer loop after the response
            // (M163 fix round — it must never ride `extra`
            // with the response). The actor is cloned so the
            // future borrows nothing of `self` (the helper needs
            // `&mut self` to render events).
            "Page.navigate" => {
                let target_id = self.require_target(&session_key)?;
                let url = params
                    .get("url")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "missing url".to_string()))?;
                let actor = self.state.actor.clone();
                let reply = self
                    .await_with_live_events(
                        actor.navigate_for(Consumer::Cdp, target_id, url.to_string()),
                        events_rx,
                        sink,
                        stream,
                    )
                    .await;
                let reply = match reply {
                    Some(reply) => reply,
                    None => {
                        return Err((
                            INVALID_REQUEST,
                            "DevTools server is shutting down".to_string(),
                        ));
                    }
                };
                match reply {
                    Some(Ok(reply)) => {
                        self.state.set_loader_id(target_id, reply.loader_id.clone());
                        let mut extra =
                            self.console_event_texts(&session_key, &reply.console_new);
                        // M96: console first, then the exception events.
                        extra.extend(self.exception_event_texts(
                            &session_key,
                            &reply.url,
                            &reply.script_errors_new,
                        ));
                        Ok((
                            json!({
                                "frameId": ServerState::frame_id(target_id),
                                "loaderId": reply.loader_id,
                            }),
                            extra,
                        ))
                    }
                    // M220 A200-M20: a failed navigation is a
                    // RESULT with `errorText` (CDP Page.navigate
                    // contract — Chrome/Playwright read it),
                    // not a protocol error.
                    Some(Err(message)) => Ok((
                        json!({
                            "frameId": ServerState::frame_id(target_id),
                            "errorText": navigate_error_text(&message),
                        }),
                        vec![],
                    )),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Reload (F2): re-navigate to the tab's current URL.
            // Same live-event wait as `Page.navigate` (M44).
            "Page.reload" => {
                let target_id = self.require_target(&session_key)?;
                let actor = self.state.actor.clone();
                let reply = self
                    .await_with_live_events(actor.reload_for(Consumer::Cdp, target_id), events_rx, sink, stream)
                    .await;
                let reply = match reply {
                    Some(reply) => reply,
                    None => {
                        return Err((
                            INVALID_REQUEST,
                            "DevTools server is shutting down".to_string(),
                        ));
                    }
                };
                match reply {
                    Some(Ok(reply)) => {
                        self.state.set_loader_id(target_id, reply.loader_id.clone());
                        let mut extra =
                            self.console_event_texts(&session_key, &reply.console_new);
                        // M96: console first, then the exception events.
                        extra.extend(self.exception_event_texts(
                            &session_key,
                            &reply.url,
                            &reply.script_errors_new,
                        ));
                        Ok((
                            json!({
                                "frameId": ServerState::frame_id(target_id),
                                "loaderId": reply.loader_id,
                            }),
                            extra,
                        ))
                    }
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // M161: `Page.setDocumentContent` — replace the
            // target's document with `html` (same URL, no
            // history push). Params `{frameId, html}`; a
            // missing `html` is `INVALID_PARAMS` (-32602).
            // Same live-event wait as `Page.reload`: the reply
            // is `{}` — the loader id + console/exception
            // extras ride in `NavigateReply` like every other
            // navigation, so the caller learns the new
            // document's loader and any console output.
            "Page.setDocumentContent" => {
                let target_id = self.require_target(&session_key)?;
                let html = params
                    .get("html")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "missing html".to_string()))?;
                let actor = self.state.actor.clone();
                let reply = self
                    .await_with_live_events(
                        actor.set_document_content(target_id, html.to_string()),
                        events_rx,
                        sink,
                        stream,
                    )
                    .await;
                let reply = match reply {
                    Some(reply) => reply,
                    None => {
                        return Err((
                            INVALID_REQUEST,
                            "DevTools server is shutting down".to_string(),
                        ));
                    }
                };
                match reply {
                    Some(Ok(reply)) => {
                        self.state.set_loader_id(target_id, reply.loader_id.clone());
                        let mut extra =
                            self.console_event_texts(&session_key, &reply.console_new);
                        extra.extend(self.exception_event_texts(
                            &session_key,
                            &reply.url,
                            &reply.script_errors_new,
                        ));
                        Ok((json!({}), extra))
                    }
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Navigation history (M52): the engine's stack,
            // `id` = the history index (documented
            // simplification — see `HistoryEntryView`).
            // `transitionType` is UNMODELED — the Playwright
            // driver never reads it; `"link"` is the value.
            // `userTypedURL` is NOT sent (Veyra does not track
            // it; the driver never reads it).
            "Page.getNavigationHistory" => {
                let target_id = self.require_target(&session_key)?;
                match self.state.actor.navigation_history(target_id).await {
                    Some(Some((current_index, entries))) => Ok((
                        json!({
                            "currentIndex": current_index,
                            "entries": entries
                                .iter()
                                .map(|e| json!({
                                    "id": e.id,
                                    "url": e.url,
                                    "title": e.title,
                                    "transitionType": "link",
                                }))
                                .collect::<Vec<_>>(),
                        }),
                        vec![],
                    )),
                    Some(None) => Err((
                        INVALID_PARAMS,
                        format!("No target with given id: {target_id}"),
                    )),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // History traversal (M52): the Playwright
            // `page.goBack()` / `page.goForward()` path
            // (`Page.getNavigationHistory` + this method).
            // Unknown entry id → -32602 (same class as M50's
            // unknown requestId).
            "Page.navigateToHistoryEntry" => {
                let target_id = self.require_target(&session_key)?;
                let entry_id = params
                    .get("entryId")
                    .and_then(Value::as_u64)
                    .ok_or((INVALID_PARAMS, "missing entryId".to_string()))?;
                self.navigate_to_history_entry(
                    target_id,
                    entry_id,
                    &session_key,
                    events_rx,
                    sink,
                    stream,
                )
                .await
            }
            // Tier 2 (M52): thin wrappers over the same engine
            // traversal — resolve current ± 1 via the history
            // read, then the same command path. The Chromium
            // driver does NOT use them (it uses
            // `getNavigationHistory` + `navigateToHistoryEntry`);
            // they exist for raw-CDP clients and for symmetry.
            // No entry in that direction → -32602 (honest
            // error, not a silent no-op).
            "Page.goBack" | "Page.goForward" => {
                let target_id = self.require_target(&session_key)?;
                let delta: i64 = if method == "Page.goBack" { -1 } else { 1 };
                let entry_id = match self.state.actor.navigation_history(target_id).await {
                    Some(Some((current_index, entries))) => {
                        let want = current_index as i64 + delta;
                        if want < 0 || want as usize >= entries.len() {
                            return Err((
                                INVALID_PARAMS,
                                if delta < 0 {
                                    "no back history entry".to_string()
                                } else {
                                    "no forward history entry".to_string()
                                },
                            ));
                        }
                        entries[want as usize].id
                    }
                    Some(None) => {
                        return Err((
                            INVALID_PARAMS,
                            format!("No target with given id: {target_id}"),
                        ));
                    }
                    None => {
                        return Err((
                            INVALID_REQUEST,
                            "DevTools server is shutting down".to_string(),
                        ));
                    }
                };
                self.navigate_to_history_entry(
                    target_id,
                    entry_id,
                    &session_key,
                    events_rx,
                    sink,
                    stream,
                )
                .await
            }
            // Screenshot (F2). PNG only: `format: "jpeg"` is an
            // error, never a fake JPEG. `captureBeyondViewport`
            // is an error (no scrolling/stitching). `clip` is a
            // real pixmap crop (M26) — never silently ignored.
            // `fromSurface` / `optimizeForSpeed` are accepted and
            // ignored (no surface/view distinction, no encoder
            // tradeoff in Veyra); `quality` is ignored for png.
            "Page.captureScreenshot" => {
                let target_id = self.require_target(&session_key)?;
                let format = params
                    .get("format")
                    .and_then(Value::as_str)
                    .unwrap_or("png");
                if format != "png" {
                    return Err((
                        INVALID_PARAMS,
                        format!("screenshot format not supported: {format} (only png)"),
                    ));
                }
                if params
                    .get("captureBeyondViewport")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    return Err((
                        INVALID_PARAMS,
                        "captureBeyondViewport is not supported".to_string(),
                    ));
                }
                // Validated BEFORE rendering (M26): an invalid
                // clip never wastes a rasterized frame.
                let clip = parse_clip(params)?;
                match self.state.actor.screenshot(target_id, clip).await {
                    Some(Ok(Some(png))) => Ok((
                        json!({ "data": encode_base64(&png) }),
                        vec![],
                    )),
                    Some(Ok(None)) => Err((
                        INVALID_PARAMS,
                        "screenshot unavailable: rasterization is disabled in this build"
                            .to_string(),
                    )),
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Screencast (M224): real raster frames on change,
            // one in flight until ack. PNG only (no JPEG encoder
            // in tree — jpeg errors, never a fake JPEG, same as
            // captureScreenshot); quality validated, ignored for png.
            "Page.startScreencast" => {
                let target_id = self.require_target(&session_key)?;
                let _ = target_id;
                let format = params.get("format").and_then(Value::as_str).unwrap_or("png");
                if format != "png" {
                    return Err((INVALID_PARAMS,
                        format!("screencast format not supported: {format} (only png)")));
                }
                if let Some(q) = params.get("quality").and_then(Value::as_i64) {
                    if !(0..=100).contains(&q) {
                        return Err((INVALID_PARAMS, "quality must be 0-100".to_string()));
                    }
                }
                let dim = |k: &str| -> Result<Option<u32>, (i64, String)> {
                    match params.get(k) {
                        None => Ok(None),
                        Some(v) => v.as_u64().filter(|&n| n > 0 && n <= 8192)
                            .map(|n| Some(n as u32))
                            .ok_or((INVALID_PARAMS, format!("{k} must be 1-8192"))),
                    }
                };
                let max_width = dim("maxWidth")?;
                let max_height = dim("maxHeight")?;
                let every_nth = match params.get("everyNthFrame") {
                    None => 1,
                    Some(v) => v.as_u64().filter(|&n| n >= 1)
                        .ok_or((INVALID_PARAMS, "everyNthFrame must be >= 1".to_string()))?,
                };
                match self.session_mut(&session_key) {
                    Some(session) => {
                        session.screencast = Some(Screencast {
                            max_width, max_height, every_nth,
                            next_session_id: 1, awaiting_ack: None,
                            candidates: 0, last_hash: None,
                        });
                        Ok((json!({}), vec![]))
                    }
                    None => Err((INVALID_PARAMS,
                        "this method requires an attached target session".to_string())),
                }
            }
            "Page.stopScreencast" => {
                self.require_target(&session_key)?;
                if let Some(session) = self.session_mut(&session_key) {
                    session.screencast = None;
                }
                Ok((json!({}), vec![]))
            }
            "Page.screencastFrameAck" => {
                self.require_target(&session_key)?;
                let ack = params.get("sessionId").and_then(Value::as_i64)
                    .ok_or((INVALID_PARAMS, "missing sessionId".to_string()))?;
                match self.session_mut(&session_key).and_then(|s| s.screencast.as_mut()) {
                    Some(sc) if sc.awaiting_ack == Some(ack) => {
                        sc.awaiting_ack = None;
                        Ok((json!({}), vec![]))
                    }
                    Some(_) => Err((INVALID_PARAMS,
                        format!("no screencast frame awaiting ack {ack}"))),
                    None => Err((INVALID_PARAMS, "screencast is not running".to_string())),
                }
            }
            // Layout metrics (M25). No parameters (extra fields
            // are ignored — Playwright sends none). All six
            // fields, numeric `f64`. `deviceScaleFactor` is
            // always 1 (the Emulation handler errors otherwise),
            // so device pixels == CSS pixels and the deprecated
            // and css* variants are numerically identical. The
            // engine has no pinch zoom, so `scale`/`zoom` are 1;
            // the offsets come from the document scroll
            // (`metrics.scroll`, M88) — honest, not guessed.
            "Page.getLayoutMetrics" => {
                let target_id = self.require_target(&session_key)?;
                match self.state.actor.layout_metrics(target_id).await {
                    Some(Ok(metrics)) => {
                        let w = metrics.viewport.width as f64;
                        let h = metrics.viewport.height as f64;
                        let cw = metrics.content_size.width as f64;
                        let ch = metrics.content_size.height as f64;
                        // M88: the document scroll offset — the
                        // layout viewport's page origin and the
                        // visual viewport's offset are the scroll,
                        // not 0 (the M25 hardcode).
                        let sx = metrics.scroll.x as f64;
                        let sy = metrics.scroll.y as f64;
                        Ok((
                            json!({
                                "layoutViewport": {
                                    "pageX": sx, "pageY": sy,
                                    "clientWidth": w, "clientHeight": h,
                                },
                                "visualViewport": {
                                    "offsetX": sx, "offsetY": sy,
                                    "pageX": sx, "pageY": sy,
                                    "clientWidth": w, "clientHeight": h,
                                    "scale": 1, "zoom": 1,
                                },
                                "contentSize": {
                                    "x": 0, "y": 0, "width": cw, "height": ch,
                                },
                                "cssLayoutViewport": {
                                    "pageX": sx, "pageY": sy,
                                    "clientWidth": w, "clientHeight": h,
                                },
                                "cssVisualViewport": {
                                    "offsetX": sx, "offsetY": sy,
                                    "pageX": sx, "pageY": sy,
                                    "clientWidth": w, "clientHeight": h,
                                    "scale": 1, "zoom": 1,
                                },
                                "cssContentSize": {
                                    "x": 0, "y": 0, "width": cw, "height": ch,
                                },
                            }),
                            vec![],
                        ))
                    }
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Bring a target to the front (F2): the engine's
            // active tab. No UI exists, so this is only
            // observable via `active_tab()`.
            // M192: Target.activateTarget = bringToFront by id.
            "Target.activateTarget" => {
                let target_id = params
                    .get("targetId")
                    .and_then(Value::as_str)
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or((INVALID_PARAMS, "activateTarget needs targetId".to_string()))?;
                match self.state.actor.bring_to_front(target_id).await {
                    Some(true) => Ok((json!({}), vec![])),
                    Some(false) => Err((INVALID_PARAMS, format!("No target with given id: {target_id}"))),
                    None => Err((INVALID_REQUEST, "DevTools server is shutting down".to_string())),
                }
            }
            "Page.bringToFront" => {
                let target_id = self.require_target(&session_key)?;
                match self.state.actor.bring_to_front(target_id).await {
                    Some(true) => Ok((json!({}), vec![])),
                    Some(false) => Err((
                        INVALID_PARAMS,
                        format!("No target with given id: {target_id}"),
                    )),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // DOM domain (M27). The node registry lives on the
            // engine (`veyra-engine-api/src/dom.rs`):
            // `nodeId == backendNodeId` (one counter), ids reset
            // on every navigation. Methods outside the M27 scope
            // (`getFrameOwner`, `setFileInputFiles`, DOM
            // mutations, `DOMSnapshot`, …) are NOT armed here
            // (`setFileInputFiles` joined in M195) —
            // they fall through to the `unknown method` error,
            // never a fake success.
            "DOM.enable" => {
                self.require_target(&session_key)?;
                if let Some(session) = self.session_mut(&session_key) {
                    session.dom_enabled = true;
                }
                Ok((json!({}), vec![]))
            }
            "DOM.disable" => {
                self.require_target(&session_key)?;
                if let Some(session) = self.session_mut(&session_key) {
                    session.dom_enabled = false;
                }
                Ok((json!({}), vec![]))
            }
            // The document node, `depth` levels deep (default 1;
            // -1 = the whole subtree; `pierce` accepted-ignored
            // — no shadow DOM, no iframes).
            "DOM.getDocument" => {
                let target_id = self.require_target(&session_key)?;
                let depth = Self::dom_depth(params, 1)?;
                let _ = params.get("pierce");
                match self
                    .state
                    .actor
                    .dom_get_document(target_id, depth)
                    .await
                {
                    Some(Ok(root)) => Ok((json!({ "root": root }), vec![])),
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // The nodeId for a JS object, plus `DOM.setChildNodes`
            // events for the ancestor path (root → … → parent),
            // emitted AFTER the response (the `dispatch` extras
            // vec) — Playwright reads the tree from the events
            // whenever they arrive.
            "DOM.requestNode" => {
                let target_id = self.require_target(&session_key)?;
                // M190: a child-frame objectId is frame-tagged
                // (`f<frame_id>:<id>`); the frame travels with
                // it so the engine resolves refs in the owning
                // runtime (the bare parse rejected tagged ids).
                let (object_id, realm) = match params.get("objectId").and_then(Value::as_str) {
                    Some(id) => self.parse_object_id(&session_key, id)?,
                    None => {
                        return Err((
                            INVALID_PARAMS,
                            "objectId is required".to_string(),
                        ));
                    }
                };
                if let Some(frame_id) = realm.frame_id() {
                    self.check_frame_owner(&session_key, frame_id).await?;
                }
                match self
                    .state
                    .actor
                    .dom_request_node(
                        target_id,
                        realm.frame_id(),
                        realm.world_key(),
                        object_id,
                    )
                    .await
                {
                    Some(Ok((node_id, events))) => {
                        let mut extra = vec![];
                        for (parent_id, nodes) in events {
                            let event_params = json!({
                                "parentId": parent_id,
                                "nodes": nodes,
                            });
                            let event = match &session_key {
                                SessionKey::Named(session_id) => CdpEvent::for_session(
                                    "DOM.setChildNodes",
                                    session_id,
                                    event_params,
                                ),
                                _ => CdpEvent::new("DOM.setChildNodes", event_params),
                            };
                            extra.push(event.to_text());
                        }
                        Ok((json!({ "nodeId": node_id }), extra))
                    }
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // M184: the iframe element owning a child frame —
            // Playwright translates click points through it.
            "DOM.getFrameOwner" => {
                let target_id = self.require_target(&session_key)?;
                let frame_id = params
                    .get("frameId")
                    .and_then(Value::as_str)
                    .and_then(|id| id.parse::<u64>().ok())
                    .ok_or((
                        INVALID_PARAMS,
                        "frameId must be a frame id string".to_string(),
                    ))?;
                match self
                    .state
                    .actor
                    .dom_get_frame_owner(target_id, frame_id)
                    .await
                {
                    Some(Ok((node_id, backend_node_id))) => Ok((
                        json!({ "nodeId": node_id, "backendNodeId": backend_node_id }),
                        vec![],
                    )),
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // The node, without children unless `depth` is given
            // (plan §3). `pierce` accepted-ignored.
            "DOM.describeNode" => {
                let target_id = self.require_target(&session_key)?;
                let (node_id, backend_node_id, object_id, frame_id, world) = self.dom_ids_checked(params, &session_key).await?;
                let depth = match params.get("depth") {
                    None => None,
                    Some(_) => Some(Self::dom_depth(params, 0)?),
                };
                let _ = params.get("pierce");
                match self
                    .state
                    .actor
                    .dom_describe_node(target_id, frame_id, world, node_id, backend_node_id, object_id, depth)
                    .await
                {
                    Some(Ok(node)) => Ok((json!({ "node": node }), vec![])),
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Wrap a node in the JS runtime and return its
            // `__veyra_refs` id. `executionContextId` names the
            // realm the caller will evaluate in (M190: it was
            // validated then discarded, so a nested frame owner
            // element was wrapped in the top runtime and
            // Playwright's hit-target check failed
            // `error:notconnected`); `objectGroup`
            // accepted-ignored. The returned object IS a node,
            // so `subtype: "node"` is set here directly — no
            // actor round-trip needed. A child-realm id is
            // frame-tagged (`f<frame>:<id>`, M179) because
            // `callFunctionOn` sends it without a contextId.
            "DOM.resolveNode" => {
                let target_id = self.require_target(&session_key)?;
                // M204 H13: the execution context names the
                // realm the wrapper is minted in — main, frame,
                // or isolated world.
                let mut context_realm: Option<RealmRef> = None;
                if let Some(context_id) = params.get("executionContextId").and_then(Value::as_u64)
                {
                    match self.realm_for_context(&session_key, context_id) {
                        Some(realm) => context_realm = Some(realm),
                        None => {
                            return Err((
                                INVALID_PARAMS,
                                format!("no execution context with id {context_id}"),
                            ));
                        }
                    }
                }
                let _ = params.get("objectGroup");
                // (M38: the objectId is threaded through — the
                // M37 arm discarded it here, so resolving by
                // objectId alone always errored.)
                let (node_id, backend_node_id, object_id, frame_id, world) = self.dom_ids_checked(params, &session_key).await?;
                // An explicit context realm wins for the wrap;
                // the objectId's own realm resolves the node.
                let (frame_id, world) = match &context_realm {
                    Some(realm) => (realm.frame_id().or(frame_id), realm.world_key().or(world)),
                    None => (frame_id, world),
                };
                let context_world = match &context_realm {
                    Some(RealmRef::World { context_id, .. }) => Some(*context_id),
                    _ => None,
                };
                match self
                    .state
                    .actor
                    .dom_resolve_node(target_id, frame_id, world, node_id, backend_node_id, object_id)
                    .await
                {
                    Some(Ok((id, owner_frame))) => Ok((
                        json!({
                            "object": {
                                "type": "object",
                                "subtype": "node",
                                "objectId": match (context_world, owner_frame) {
                                    (Some(context_id), _) => {
                                        Self::world_object_id(context_id, id)
                                    }
                                    (None, Some(frame)) => {
                                        Self::frame_object_id(frame, id)
                                    }
                                    (None, None) => id.to_string(),
                                },
                            }
                        }),
                        vec![],
                    )),
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Quads relative to the viewport (scroll-adjusted).
            // One quad per line fragment for an inline element,
            // else the content-box quad.
            "DOM.getContentQuads" => {
                let target_id = self.require_target(&session_key)?;
                let (node_id, backend_node_id, object_id, frame_id, world) = self.dom_ids_checked(params, &session_key).await?;
                match self
                    .state
                    .actor
                    .dom_get_content_quads(target_id, frame_id, world, node_id, backend_node_id, object_id)
                    .await
                {
                    Some(Ok(quads)) => Ok((json!({ "quads": quads }), vec![])),
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Content/padding/border/margin quads + border-box
            // width/height.
            "DOM.getBoxModel" => {
                let target_id = self.require_target(&session_key)?;
                let (node_id, backend_node_id, object_id, frame_id, world) = self.dom_ids_checked(params, &session_key).await?;
                match self
                    .state
                    .actor
                    .dom_get_box_model(target_id, frame_id, world, node_id, backend_node_id, object_id)
                    .await
                {
                    Some(Ok(model)) => Ok((json!({ "model": model }), vec![])),
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Real since M88 (was an M27 no-op): scrolls the
            // node's scrollable ancestors (nearest/nearest).
            // `rect` accepted-ignored.
            "DOM.scrollIntoViewIfNeeded" => {
                let target_id = self.require_target(&session_key)?;
                let (node_id, backend_node_id, object_id, frame_id, world) = self.dom_ids_checked(params, &session_key).await?;
                let _ = params.get("rect");
                match self
                    .state
                    .actor
                    .dom_scroll_into_view(target_id, frame_id, world, node_id, backend_node_id, object_id)
                    .await
                {
                    Some(Ok(())) => Ok((json!({}), vec![])),
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // M195: set a file input's selected files from
            // disk paths (Playwright `setInputFiles`,
            // Puppeteer `uploadFile`). The paths are read
            // HERE (server side, like Chrome); a missing file
            // or a non-file-input node is an honest error.
            "DOM.setFileInputFiles" => {
                let target_id = self.require_target(&session_key)?;
                let (node_id, backend_node_id, object_id, frame_id, world) = self.dom_ids_checked(params, &session_key).await?;
                let paths: Vec<String> = match params.get("files").and_then(Value::as_array) {
                    Some(arr) => {
                        let mut paths = Vec::new();
                        for item in arr {
                            match item.as_str() {
                                Some(path) => paths.push(path.to_string()),
                                None => {
                                    return Err((
                                        INVALID_PARAMS,
                                        "files must be an array of path strings".to_string(),
                                    ));
                                }
                            }
                        }
                        paths
                    }
                    None => {
                        return Err((
                            INVALID_PARAMS,
                            "files is required (an array of paths)".to_string(),
                        ));
                    }
                };
                let files = crate::actor::read_selected_files(&paths)
                    .map_err(|message| (INVALID_PARAMS, message))?;
                match self
                    .state
                    .actor
                    .dom_set_file_input_files(
                        target_id,
                        frame_id,
                        world,
                        node_id,
                        backend_node_id,
                        object_id,
                        files,
                    )
                    .await
                {
                    Some(Ok(())) => Ok((json!({}), vec![])),
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Accessibility domain (M153): the tree is built
            // from the DOM plus computed style, statelessly, on
            // every call (`crates/veyra-engine-api/src/ax.rs`).
            // `enable`/`disable` flip the session flag (the
            // protocol requires `enable()` before
            // `getRootAXNode`, `getAXNodeAndAncestors` and
            // `getChildAXNodes`; the other three query methods
            // work without it). M163 events: `loadComplete`
            // rides the post-command step (see
            // `ax_load_complete`) and `nodesUpdated` rides the
            // post-command step (see `ax_nodes_updated`) —
            // both only to `ax_enabled` sessions; the six query
            // methods also record what the session has seen
            // (see `record_ax_response`).
            "Accessibility.enable" => {
                self.require_target(&session_key)?;
                if let Some(session) = self.session_mut(&session_key) {
                    session.ax_enabled = true;
                }
                Ok((json!({}), vec![]))
            }
            "Accessibility.disable" => {
                self.require_target(&session_key)?;
                if let Some(session) = self.session_mut(&session_key) {
                    session.ax_enabled = false;
                }
                Ok((json!({}), vec![]))
            }
            // The subtree of one DOM node (no ids = the
            // document root); `fetchRelatives` defaults to
            // true per the live protocol text and adds the
            // ancestors and the siblings of the node and of
            // each ancestor (siblings without their subtrees).
            "Accessibility.getPartialAXTree" => {
                let target_id = self.require_target(&session_key)?;
                let (node_id, backend_node_id, object_id, frame_id, world) = self.ax_ids_checked(params, &session_key).await?;
                let fetch_relatives = params
                    .get("fetchRelatives")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                match self
                    .state
                    .actor
                    .ax_get_partial_tree(target_id, frame_id, world, node_id, backend_node_id, object_id, fetch_relatives)
                    .await
                {
                    Some(Ok(tree)) => {
                        if let Some(session) = self.session_mut(&session_key) {
                            Self::record_ax_response(session, &tree);
                        }
                        Ok((tree, vec![]))
                    },
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // The whole tree; `depth` absent / -1 = unlimited,
            // 0 = the root only.
            "Accessibility.getFullAXTree" => {
                let target_id = self.require_target(&session_key)?;
                let depth = Self::dom_depth(params, -1)?;
                match self
                    .state
                    .actor
                    .ax_get_full_tree(target_id, Some(depth))
                    .await
                {
                    Some(Ok(tree)) => {
                        if let Some(session) = self.session_mut(&session_key) {
                            Self::record_ax_response(session, &tree);
                        }
                        Ok((tree, vec![]))
                    },
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            "Accessibility.getRootAXNode" => {
                let target_id = self.require_target(&session_key)?;
                self.require_ax_enabled(&session_key)?;
                match self.state.actor.ax_get_root_node(target_id).await {
                    Some(Ok(node)) => {
                        if let Some(session) = self.session_mut(&session_key) {
                            Self::record_ax_response(session, &node);
                        }
                        Ok((node, vec![]))
                    },
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            "Accessibility.getAXNodeAndAncestors" => {
                let target_id = self.require_target(&session_key)?;
                self.require_ax_enabled(&session_key)?;
                let (node_id, backend_node_id, object_id, frame_id, world) = self.dom_ids_checked(params, &session_key).await?;
                match self
                    .state
                    .actor
                    .ax_get_node_and_ancestors(target_id, frame_id, world, node_id, backend_node_id, object_id)
                    .await
                {
                    Some(Ok(tree)) => {
                        if let Some(session) = self.session_mut(&session_key) {
                            Self::record_ax_response(session, &tree);
                        }
                        Ok((tree, vec![]))
                    },
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            "Accessibility.getChildAXNodes" => {
                let target_id = self.require_target(&session_key)?;
                self.require_ax_enabled(&session_key)?;
                let ax_node_id = params
                    .get("axNodeId")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "axNodeId must be a string".to_string()))?;
                match self
                    .state
                    .actor
                    .ax_get_child_nodes(target_id, ax_node_id.to_string())
                    .await
                {
                    Some(Ok(tree)) => {
                        if let Some(session) = self.session_mut(&session_key) {
                            Self::record_ax_response(session, &tree);
                        }
                        Ok((tree, vec![]))
                    },
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Query a DOM node's subtree for a role and/or an
            // accessible name (exact, case-sensitive); neither
            // filter returns the whole subtree, ignored nodes
            // included. A DOM node is required (per the
            // protocol description); no `enable()` needed.
            "Accessibility.queryAXTree" => {
                let target_id = self.require_target(&session_key)?;
                let (node_id, backend_node_id, object_id, frame_id, world) = self.dom_ids_checked(params, &session_key).await?;
                let accessible_name = params
                    .get("accessibleName")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let role = params
                    .get("role")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                match self
                    .state
                    .actor
                    .ax_query_tree(
                        target_id,
                        frame_id,
                        world,
                        node_id,
                        backend_node_id,
                        object_id,
                        accessible_name,
                        role,
                    )
                    .await
                {
                    Some(Ok(tree)) => {
                        if let Some(session) = self.session_mut(&session_key) {
                            Self::record_ax_response(session, &tree);
                        }
                        Ok((tree, vec![]))
                    },
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Input domain (M37/M38/M40): `dispatchMouseEvent`
            // (M37), `dispatchKeyEvent` (M38), `dispatchTouchEvent`
            // (M40). The engine hit-tests the point and dispatches
            // the events; a point with no hit target is a success
            // with no event (Chrome dispatches no element event
            // for an empty point either). `force` is accepted and IGNORED;
            // `modifiers` reaches the event (M235). `mouseWheel` (M88)
            // wheel-scrolls the innermost scrollable ancestor
            // under the point (`x`/`y`/`deltaX`/`deltaY` default
            // to 0); `back` / `forward` buttons are an error (no
            // navigation history); any other `type` is an error.
            // `insertText` is armed in its own arm below (M38).
            "Input.dispatchMouseEvent" => {
                let target_id = self.require_target(&session_key)?;
                let event_type = params
                    .get("type")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "type must be a string".to_string()))?;
                // M88: `mouseWheel` is its own path — it takes
                // deltas, not buttons, and never errors when
                // nothing scrolls.
                if event_type == "mouseWheel" {
                    let x = params
                        .get("x")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    let y = params
                        .get("y")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    let delta_x = params
                        .get("deltaX")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    let delta_y = params
                        .get("deltaY")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    return match self
                        .state
                        .actor
                        .wheel_scroll(target_id, x as f32, y as f32, delta_x as f32, delta_y as f32)
                        .await
                    {
                        Some(()) => Ok((json!({}), vec![])),
                        None => Err((
                            INVALID_REQUEST,
                            "DevTools server is shutting down".to_string(),
                        )),
                    };
                }
                let kind = match event_type {
                    "mouseMoved" => MouseEventKind::Moved,
                    "mousePressed" => MouseEventKind::Pressed,
                    "mouseReleased" => MouseEventKind::Released,
                    other => {
                        return Err((
                            INVALID_PARAMS,
                            format!("unknown mouse event type: {other}"),
                        ));
                    }
                };
                let x = params
                    .get("x")
                    .and_then(Value::as_f64)
                    .ok_or((INVALID_PARAMS, "x must be a number".to_string()))?;
                let y = params
                    .get("y")
                    .and_then(Value::as_f64)
                    .ok_or((INVALID_PARAMS, "y must be a number".to_string()))?;
                let button = match params.get("button").and_then(Value::as_str) {
                    None | Some("none") => 0,
                    Some("left") => 0,
                    Some("middle") => 1,
                    Some("right") => 2,
                    Some("back") | Some("forward") => {
                        return Err((INVALID_PARAMS, "unsupported operation".to_string()));
                    }
                    Some(other) => {
                        return Err((
                            INVALID_PARAMS,
                            format!("unknown mouse button: {other}"),
                        ));
                    }
                };
                let buttons = params
                    .get("buttons")
                    .and_then(Value::as_i64)
                    .map(|n| n as i32)
                    .unwrap_or(0);
                let click_count = params
                    .get("clickCount")
                    .and_then(Value::as_i64)
                    .map(|n| n as i32)
                    .unwrap_or(1);
                // M235: CDP modifiers mask (1=Alt, 2=Ctrl,
                // 4=Meta, 8=Shift) reaches the MouseEvent.
                let modifiers = params
                    .get("modifiers")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32;
                let _ = params.get("force");
                match self
                    .state
                    .actor
                    .dispatch_mouse_event(target_id, kind, x, y, button, buttons, click_count, modifiers)
                    .await
                {
                    Some(()) => Ok((json!({}), vec![])),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // `Input.dispatchTouchEvent` (M40): `touchStart` /
            // `touchMove` / `touchEnd` / `touchCancel`.
            // `touchPoints` is an array of `{x, y}` (the driver
            // sends only that for a tap); `id` defaults to the
            // point's index, `radiusX` / `radiusY` to 1,
            // `rotationAngle` to 0, `force` to 1. An EMPTY
            // `touchPoints` is legal for `touchEnd` — it ends
            // every active touch (the driver shape). `modifiers`
            // and `timestamp` are accepted and ignored. Any other
            // `type` is an error, never a silent no-op.
            "Input.dispatchTouchEvent" => {
                let target_id = self.require_target(&session_key)?;
                let event_type = params
                    .get("type")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "type must be a string".to_string()))?;
                let kind = match event_type {
                    "touchStart" => TouchEventKind::Start,
                    "touchMove" => TouchEventKind::Move,
                    "touchEnd" => TouchEventKind::End,
                    "touchCancel" => TouchEventKind::Cancel,
                    other => {
                        return Err((
                            INVALID_PARAMS,
                            format!("unknown touch event type: {other}"),
                        ));
                    }
                };
                let mut points = Vec::new();
                if let Some(Value::Array(items)) = params.get("touchPoints") {
                    for (index, item) in items.iter().enumerate() {
                        let x = item
                            .get("x")
                            .and_then(Value::as_f64)
                            .ok_or((INVALID_PARAMS, "touchPoints[].x must be a number".to_string()))?;
                        let y = item
                            .get("y")
                            .and_then(Value::as_f64)
                            .ok_or((INVALID_PARAMS, "touchPoints[].y must be a number".to_string()))?;
                        points.push(TouchPointInput {
                            id: item.get("id").and_then(Value::as_i64).unwrap_or(index as i64),
                            x,
                            y,
                            radius_x: item
                                .get("radiusX")
                                .and_then(Value::as_f64)
                                .unwrap_or(1.0),
                            radius_y: item
                                .get("radiusY")
                                .and_then(Value::as_f64)
                                .unwrap_or(1.0),
                            rotation_angle: item
                                .get("rotationAngle")
                                .and_then(Value::as_f64)
                                .unwrap_or(0.0),
                            force: item.get("force").and_then(Value::as_f64).unwrap_or(1.0),
                        });
                    }
                }
                let _ = params.get("modifiers");
                let _ = params.get("timestamp");
                match self
                    .state
                    .actor
                    .dispatch_touch_event(target_id, kind, points)
                    .await
                {
                    Some(()) => Ok((json!({}), vec![])),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // `Input.dispatchKeyEvent` (M38): `keyDown` /
            // `rawKeyDown` / `keyUp` / `char`. `key` / `code` /
            // `text` are strings (default `""`); `text` is what
            // the key produces — `unmodifiedText` is accepted
            // and ignored (the driver sends both; `text` wins).
            // `windowsVirtualKeyCode` (default 0) becomes the
            // event's `keyCode`; `location` (default 0) and the
            // CDP `modifiers` mask (default 0; 1=Alt, 2=Ctrl,
            // 4=Meta, 8=Shift) decode in the runtime. `commands`
            // (macOS) is accepted-ignored. Any other `type` is
            // an error, never a silent no-op.
            "Input.dispatchKeyEvent" => {
                let target_id = self.require_target(&session_key)?;
                let event_type = params
                    .get("type")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "type must be a string".to_string()))?;
                let kind = match event_type {
                    "keyDown" => KeyEventKind::KeyDown,
                    "rawKeyDown" => KeyEventKind::RawKeyDown,
                    "keyUp" => KeyEventKind::KeyUp,
                    "char" => KeyEventKind::Char,
                    other => {
                        return Err((
                            INVALID_PARAMS,
                            format!("unknown key event type: {other}"),
                        ));
                    }
                };
                let key = params
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let code = params
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let text = params
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let _ = params.get("unmodifiedText");
                let _ = params.get("commands");
                let vk_code = params
                    .get("windowsVirtualKeyCode")
                    .and_then(Value::as_i64)
                    .map(|n| n as i32)
                    .unwrap_or(0);
                let location = params
                    .get("location")
                    .and_then(Value::as_i64)
                    .map(|n| n as i32)
                    .unwrap_or(0);
                let modifiers = params
                    .get("modifiers")
                    .and_then(Value::as_u64)
                    .map(|n| n as u32)
                    .unwrap_or(0);
                match self
                    .state
                    .actor
                    .dispatch_key_event(
                        target_id, kind, key, code, text, vk_code, location, modifiers,
                    )
                    .await
                {
                    Some(()) => Ok((json!({}), vec![])),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // `Input.insertText` (M38): insert text at the caret
            // of the focused editable element. `text` is required
            // and must be a string; the reply carries whether
            // anything was inserted (false = no editable target,
            // or `beforeinput` prevented) — the CDP result itself
            // is `{}` either way, like Chrome's.
            "Input.insertText" => {
                let target_id = self.require_target(&session_key)?;
                let text = params
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "text must be a string".to_string()))?
                    .to_string();
                match self.state.actor.insert_text(target_id, text).await {
                    Some(_) => Ok((json!({}), vec![])),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Runtime domain (F2). `enable` records the client's
            // interest on this session AND — M130, per the CDP
            // contract (V8 `js_protocol.pdl`, Runtime `command
            // enable`: "When the reporting gets enabled the event
            // will be sent immediately for each existing execution
            // context") — replays `executionContextCreated` for
            // the session's existing contexts (main world first,
            // then each isolated world it created), created-only:
            // the contexts still exist, so no `destroyed` is
            // emitted for them. The replay happens ONLY on the
            // `false -> true` transition: a second `enable` while
            // already enabled re-emits nothing (a duplicate
            // `created` for the same context id would make
            // Playwright create a second `FrameExecutionContext`
            // and destroy the first). The replay needs the
            // target's current URL (origin + `frameId` come from
            // it); it is read live from the engine via
            // `actor.get_target` — the same source
            // `Target.getTargetInfo` uses — so a worker session's
            // script URL resolves too (`target_info_for`
            // handles worker ids). If the target is gone, the
            // flag is still set but nothing is replayed: there
            // is no live context to report. The default page
            // session (`SessionKey::Default`, a
            // `/devtools/page/{id}` connection) replays with the
            // no-session-id event shape, like the
            // `ContextsRecreated` arm's `None` case.
            "Runtime.enable" => {
                let target_id = self.require_target(&session_key)?;
                let session_id = match &session_key {
                    SessionKey::Named(id) => Some(id.as_str()),
                    // Default: no session id on the events.
                    // Browser: unreachable — `require_target`
                    // errors above — but harmless to treat as
                    // default-shaped.
                    _ => None,
                };
                let already_enabled = self
                    .session(&session_key)
                    .map(|s| s.runtime_enabled)
                    .unwrap_or(false);
                if already_enabled {
                    return Ok((json!({}), vec![]));
                }
                // Resolve the target's current URL BEFORE setting
                // the flag: `get_target` awaits the engine, and
                // the flag must only be set once the replay is
                // decided (a shutdown error leaves the old state
                // untouched).
                let url = match self.state.actor.get_target(target_id).await {
                    Some(Some(info)) => Some(info.url),
                    Some(None) => None,
                    None => {
                        return Err((
                            INVALID_REQUEST,
                            "DevTools server is shutting down".to_string(),
                        ));
                    }
                };
                if let Some(session) = self.session_mut(&session_key) {
                    session.runtime_enabled = true;
                }
                let mut texts = match url {
                    Some(url) => self.session(&session_key).map_or(vec![], |session| {
                        Self::context_created_texts(session_id, session, target_id, &url)
                    }),
                    None => vec![],
                };
                // M179: replay child-frame contexts too (frames
                // that existed before Runtime.enable — their
                // frameAttached already went out on Page.enable
                // or will be read via getFrameTree). Mint
                // context ids for frames this session has not
                // seen yet.
                let frames = self
                    .state
                    .actor
                    .get_frames(target_id)
                    .await
                    .unwrap_or_default();
                for frame in &frames {
                    let context_id = match self.session_mut(&session_key) {
                        Some(session) => *session
                            .frame_contexts
                            .entry(frame.frame_id)
                            .or_insert_with(|| {
                                next_context_id()
                            }),
                        None => continue,
                    };
                    let params = json!({
                        "context": {
                            "id": context_id,
                            "origin": origin_of(&frame.url),
                            "name": "",
                            "auxData": {
                                "isDefault": true,
                                "type": "default",
                                "frameId": frame.frame_id.to_string(),
                            },
                        },
                    });
                    let event = match session_id {
                        Some(sid) => CdpEvent::for_session(
                            "Runtime.executionContextCreated",
                            sid,
                            params,
                        ),
                        None => CdpEvent::new("Runtime.executionContextCreated", params),
                    };
                    texts.push(event.to_text());
                }
                Ok((json!({}), texts))
            }
            // `Runtime.disable` only clears the flag (M130: so a
            // later re-enable replays again — the shape
            // Playwright's own WebView workaround relies on,
            // repeating disable/enable until the main context
            // appears).
            "Runtime.disable" => {
                self.require_target(&session_key)?;
                if let Some(session) = self.session_mut(&session_key) {
                    session.runtime_enabled = false;
                }
                Ok((json!({}), vec![]))
            }
            // Evaluate an expression on the target (F2). A
            // throwing expression returns `exceptionDetails`, not
            // a transport error. `awaitPromise: true` awaits a
            // Promise completion value via the engine's
            // `evaluate_js_awaited`. `returnByValue: true` adds a
            // serialized JSON `value` to object results (M30);
            // `returnByValue: false` (or absent) keeps the
            // handle-only form for objects — primitives always
            // carry `value`/`unserializableValue` either way
            // (they have no handle to reference; Chrome does the
            // same). `includeCommandLineAPI` is not supported
            // (the engine has no such API).
            "Runtime.evaluate" => {
                let target_id = self.require_target(&session_key)?;
                let expression = params
                    .get("expression")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "missing expression".to_string()))?;
                // M179/M204 H13: a contextId may name a child
                // frame's context or an isolated world — route
                // the evaluate to that realm.
                let realm = match params.get("contextId").and_then(Value::as_u64) {
                    Some(context_id) => match self.realm_for_context(&session_key, context_id) {
                        Some(realm) => realm,
                        None => {
                            return Err((
                                INVALID_PARAMS,
                                format!("no execution context with id {context_id}"),
                            ));
                        }
                    },
                    None => RealmRef::Main,
                };
                if params
                    .get("includeCommandLineAPI")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    return Err((
                        INVALID_PARAMS,
                        "includeCommandLineAPI is not supported".to_string(),
                    ));
                }
                let await_promise = params
                    .get("awaitPromise")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let return_by_value = params
                    .get("returnByValue")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                // M120: a worker session evaluates in the worker
                // runtime (owning tab + worker id resolved
                // through the actor); a page session takes the
                // existing path.
                let worker = self.worker_target(&session_key).await;
                let frame_id = realm.frame_id();
                let world = realm.world_key();
                // M163: wait with live events (same as the
                // navigate arms): a `document.write` rewrite
                // inside the evaluate navigates, and the actor
                // broadcasts the final burst before the reply
                // is produced — the post-reply drain runs the
                // `LoadFired` arm (arming `pending_ax_load`)
                // BEFORE the post-step, so `loadComplete`
                // rides this command's batch instead of the
                // next one. Without it the burst is only
                // consumed by the outer loop after the
                // response, and `page.setContent` gets no
                // `loadComplete` at all (the gate ends).
                // (M163 fix round: the trio's TEXTS no longer
                // ride `extra` — they are stashed in
                // `pending_trio` / `pending_prompt` for the
                // outer loop; only the flag matters here.)
                let actor = self.state.actor.clone();
                let outcome = self
                    .await_with_live_events(
                        async {
                            match (worker, frame_id) {
                                (Some((tab_id, worker_id)), _) => {
                                    actor
                                        .evaluate_worker(
                                            tab_id,
                                            worker_id,
                                            expression.to_string(),
                                            await_promise,
                                            Some(CDP_AWAIT_WAIT),
                                        )
                                        .await
                                }
                                (None, Some(frame_id)) => {
                                    actor
                                        .evaluate_frame_world(
                                            frame_id,
                                            world.clone(),
                                            expression.to_string(),
                                            await_promise,
                                            Some(CDP_AWAIT_WAIT),
                                        )
                                        .await
                                }
                                (None, None) => {
                                    actor
                                        .evaluate_for(
                                            Consumer::Cdp,
                                            target_id,
                                            expression.to_string(),
                                            await_promise,
                                            Some(CDP_AWAIT_WAIT),
                                            world.clone(),
                                        )
                                        .await
                                }
                            }
                        },
                        events_rx,
                        sink,
                        stream,
                    )
                    .await;
                match outcome {
                    Some(Some(outcome)) => {
                        let mut event_texts =
                            self.console_event_texts(&session_key, &outcome.console_new);
                        // M96: console first, then the exception events.
                        event_texts.extend(self.exception_event_texts(
                            &session_key,
                            &outcome.url,
                            &outcome.script_errors_new,
                        ));
                        match outcome.result {
                            Ok(value) => {
                                // M30: `returnByValue: true` adds
                                // a serialized `value` to object
                                // results (see
                                // `maybe_add_return_value`);
                                // `returnByValue: false` keeps the
                                // M21 handle-only form. Primitives
                                // always carry `value` (they have
                                // no handle to reference — Chrome
                                // does the same). A node result
                                // carries `subtype: "node"` (M27
                                // baseline): without it Playwright's
                                // `createHandle` builds a plain
                                // JSHandle and `page.$` returns
                                // null.
                                let mut object = js_value_to_remote_object(&value);
                                if let JsValue::Object(id) = &value {
                                    // M120: a worker result is
                                    // never a DOM node (a worker
                                    // has no document) — skip the
                                    // subtype check; a page result
                                    // keeps it.
                                    let is_node = match (worker, frame_id) {
                                        (Some(_), _) => false,
                                        (None, Some(frame_id)) => self
                                            .state
                                            .actor
                                            .object_subtype_frame(
                                                frame_id,
                                                world.clone(),
                                                *id,
                                            )
                                            .await
                                            .unwrap_or(false),
                                        (None, None) => self
                                            .state
                                            .actor
                                            .object_subtype(
                                                target_id,
                                                world.clone(),
                                                *id,
                                            )
                                            .await
                                            .unwrap_or(false),
                                    };
                                    if is_node {
                                        if let Some(map) = object.as_object_mut() {
                                            map.insert("subtype".to_string(), json!("node"));
                                        }
                                    }
                                }
                                if let Some(map) = object.as_object_mut() {
                                    match (worker, frame_id) {
                                        (Some((tab_id, worker_id)), _) => {
                                            self.maybe_add_return_value_worker(
                                                tab_id,
                                                worker_id,
                                                map,
                                                &value,
                                                return_by_value,
                                            )
                                            .await;
                                        }
                                        (None, Some(frame_id)) => {
                                            self.maybe_add_return_value_frame(
                                                frame_id,
                                                world.clone(),
                                                map,
                                                &value,
                                                return_by_value,
                                            )
                                            .await;
                                        }
                                        (None, None) => {
                                            self.maybe_add_return_value(
                                                target_id,
                                                world.clone(),
                                                map,
                                                &value,
                                                return_by_value,
                                            )
                                            .await;
                                        }
                                    }
                                }
                                Self::tag_realm_object(&mut object, &realm);
                                Ok((json!({ "result": object }), event_texts))
                            }
                            Err(error) => {
                                let details =
                                    js_error_to_exception_details(&error, Some(&outcome.url));
                                let object = json!({
                                    "type": "object",
                                    "subtype": "error",
                                    "description": error.message,
                                });
                                Ok((
                                    json!({
                                        "result": object,
                                        "exceptionDetails": details,
                                    }),
                                    event_texts,
                                ))
                            }
                        }
                    }
                    _ => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Call a function with a `this` value and arguments
            // (F2 — log-driven: Playwright's `page.evaluate`
            // runs through the utility script via this method;
            // without it every evaluate fails and Playwright
            // rewrites the -32601 as "Execution context was
            // destroyed"). Object arguments and `this` pass by
            // their real ids (`boa_to_host` stored them in the
            // runtime's refs; a stale id is a transport error,
            // not a throw). Plain JSON values map directly;
            // composite ones are materialized in the page as
            // literals, so the structure the client serialized
            // reaches the page exactly. `userGesture` is
            // accepted and ignored — the engine has no
            // gesture-gated APIs, so the flag changes nothing
            // observable. A throw inside the called function is
            // `exceptionDetails`, like `Runtime.evaluate`.
            "Runtime.callFunctionOn" => {
                let target_id = self.require_target(&session_key)?;
                let function_declaration = params
                    .get("functionDeclaration")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "missing functionDeclaration".to_string()))?;
                // M179/M204 H13: executionContextId may name a
                // child frame's context or an isolated world.
                let mut realm: Option<RealmRef> = match params
                    .get("executionContextId")
                    .and_then(Value::as_u64)
                {
                    Some(context_id) => match self.realm_for_context(&session_key, context_id) {
                        Some(realm) => Some(realm),
                        None => {
                            return Err((
                                INVALID_PARAMS,
                                format!("no execution context with id {context_id}"),
                            ));
                        }
                    },
                    None => None,
                };
                // M53: the actor takes `this` as a `CallArgument`
                // (BiDi may pass a node sharedId); CDP only ever
                // passes a plain object id.
                // M179/M204: a tagged objectId selects its
                // realm when no executionContextId did; a tag
                // naming a DIFFERENT realm than the context is
                // an honest error (refs are per-realm).
                fn merge_realm(
                    realm: &mut Option<RealmRef>,
                    tagged: RealmRef,
                ) -> Result<(), (i64, String)> {
                    match (&*realm, &tagged) {
                        (None, _) => *realm = Some(tagged),
                        (Some(_), RealmRef::Main) => {}
                        (Some(RealmRef::Frame(a)), RealmRef::Frame(b)) if a == b => {}
                        (
                            Some(RealmRef::World { context_id: a, .. }),
                            RealmRef::World { context_id: b, .. },
                        ) if a == b => {}
                        _ => {
                            return Err((
                                INVALID_PARAMS,
                                "objectId realm does not match execution context"
                                    .to_string(),
                            ));
                        }
                    }
                    Ok(())
                }
                let this_object = match params.get("objectId").and_then(Value::as_str) {
                    Some(id) => {
                        let (numeric, tagged) = self.parse_object_id(&session_key, id)?;
                        merge_realm(&mut realm, tagged)?;
                        Some(CallArgument::ObjectId(numeric))
                    }
                    None => None,
                };
                let mut args = vec![];
                if let Some(list) = params.get("arguments").and_then(Value::as_array) {
                    for arg in list {
                        if let Some(object_id) = arg.get("objectId").and_then(Value::as_str) {
                            let (numeric, tagged) =
                                self.parse_object_id(&session_key, object_id)?;
                            merge_realm(&mut realm, tagged)?;
                            args.push(CallArgument::ObjectId(numeric));
                        } else if let Some(value) = arg.get("value") {
                            match json_to_js_value(value) {
                                Some(v) => args.push(CallArgument::Value(v)),
                                // Composite: materialize as a
                                // literal in the page.
                                None => args.push(CallArgument::Json(value.to_string())),
                            }
                        } else if let Some(unserializable) =
                            arg.get("unserializableValue").and_then(Value::as_str)
                        {
                            let n = match unserializable {
                                "NaN" => f64::NAN,
                                "Infinity" => f64::INFINITY,
                                "-Infinity" => f64::NEG_INFINITY,
                                "-0" => -0.0,
                                _ => {
                                    return Err((
                                        INVALID_PARAMS,
                                        format!(
                                            "invalid unserializableValue: {unserializable}"
                                        ),
                                    ));
                                }
                            };
                            args.push(CallArgument::Value(JsValue::Number(n)));
                        } else {
                            // No objectId and no value: Chrome
                            // treats the argument as `undefined`.
                            args.push(CallArgument::Value(JsValue::Undefined));
                        }
                    }
                }
                let realm = realm.unwrap_or(RealmRef::Main);
                let frame_id = realm.frame_id();
                let world = realm.world_key();
                if let Some(frame_id) = frame_id {
                    self.check_frame_owner(&session_key, frame_id).await?;
                }
                let _ = params.get("userGesture");
                // M30: `returnByValue: true` adds a serialized
                // JSON `value` to object results (see
                // `maybe_add_return_value` in the `Ok` branch
                // below); `false`/absent keeps the handle-only
                // form.
                let return_by_value = params
                    .get("returnByValue")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let await_promise = params
                    .get("awaitPromise")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                // M120: a worker session calls in the worker
                // runtime (same routing as the evaluate arm
                // above).
                let worker = self.worker_target(&session_key).await;
                // M163: wait with live events (same as the
                // evaluate arm above and the navigate arms):
                // a `document.write` rewrite inside the called
                // function navigates, and the post-reply drain
                // runs the `LoadFired` arm before the
                // post-step, so `loadComplete` rides this
                // command's batch. Playwright's `page.setContent`
                // drives the write through this method.
                // (M163 fix round: the trio's TEXTS no longer
                // ride `extra` — they are stashed in
                // `pending_trio` / `pending_prompt` for the
                // outer loop; only the flag matters here.)
                let actor = self.state.actor.clone();
                let outcome = self
                    .await_with_live_events(
                        async {
                            match (worker, frame_id) {
                                (Some((tab_id, worker_id)), _) => {
                                    actor
                                        .call_function_on_worker(
                                            tab_id,
                                            worker_id,
                                            function_declaration.to_string(),
                                            this_object,
                                            args,
                                            await_promise,
                                            Some(CDP_AWAIT_WAIT),
                                        )
                                        .await
                                }
                                (None, Some(frame_id)) => {
                                    actor
                                        .call_function_on_frame_world(
                                            frame_id,
                                            world.clone(),
                                            function_declaration.to_string(),
                                            this_object,
                                            args,
                                            await_promise,
                                            Some(CDP_AWAIT_WAIT),
                                        )
                                        .await
                                }
                                (None, None) => {
                                    actor
                                        .call_function_on_for(
                                            Consumer::Cdp,
                                            target_id,
                                            function_declaration.to_string(),
                                            this_object,
                                            args,
                                            await_promise,
                                            Some(CDP_AWAIT_WAIT),
                                            world.clone(),
                                        )
                                        .await
                                }
                            }
                        },
                        events_rx,
                        sink,
                        stream,
                    )
                    .await;
                match outcome {
                    Some(Some(outcome)) => {
                        let mut event_texts =
                            self.console_event_texts(&session_key, &outcome.console_new);
                        // M96: console first, then the exception events.
                        event_texts.extend(self.exception_event_texts(
                            &session_key,
                            &outcome.url,
                            &outcome.script_errors_new,
                        ));
                        match outcome.result {
                            Ok(value) => {
                                // M30: `returnByValue: true` adds
                                // a serialized `value` to object
                                // results (see
                                // `maybe_add_return_value`);
                                // `returnByValue: false` keeps the
                                // M21 handle-only form. Primitives
                                // always carry `value`. A node
                                // result carries `subtype: "node"`
                                // (M27 baseline — see the evaluate
                                // arm above).
                                let mut object = js_value_to_remote_object(&value);
                                if let JsValue::Object(id) = &value {
                                    // M120: a worker result is
                                    // never a DOM node (see the
                                    // evaluate arm above).
                                    let is_node = match (worker, frame_id) {
                                        (Some(_), _) => false,
                                        (None, Some(frame_id)) => self
                                            .state
                                            .actor
                                            .object_subtype_frame(
                                                frame_id,
                                                world.clone(),
                                                *id,
                                            )
                                            .await
                                            .unwrap_or(false),
                                        (None, None) => self
                                            .state
                                            .actor
                                            .object_subtype(
                                                target_id,
                                                world.clone(),
                                                *id,
                                            )
                                            .await
                                            .unwrap_or(false),
                                    };
                                    if is_node {
                                        if let Some(map) = object.as_object_mut() {
                                            map.insert("subtype".to_string(), json!("node"));
                                        }
                                    }
                                }
                                if let Some(map) = object.as_object_mut() {
                                    match (worker, frame_id) {
                                        (Some((tab_id, worker_id)), _) => {
                                            self.maybe_add_return_value_worker(
                                                tab_id,
                                                worker_id,
                                                map,
                                                &value,
                                                return_by_value,
                                            )
                                            .await;
                                        }
                                        (None, Some(frame_id)) => {
                                            self.maybe_add_return_value_frame(
                                                frame_id,
                                                world.clone(),
                                                map,
                                                &value,
                                                return_by_value,
                                            )
                                            .await;
                                        }
                                        (None, None) => {
                                            self.maybe_add_return_value(
                                                target_id,
                                                world.clone(),
                                                map,
                                                &value,
                                                return_by_value,
                                            )
                                            .await;
                                        }
                                    }
                                }
                                Self::tag_realm_object(&mut object, &realm);
                                Ok((json!({ "result": object }), event_texts))
                            }
                            Err(error) => {
                                // Host errors (exact messages
                                // from the runtime/engine) are
                                // transport errors: the call never
                                // ran as JS. Anything else is a
                                // throw inside the function, and
                                // becomes `exceptionDetails`. (A
                                // page throwing an error whose
                                // message exactly equals one of
                                // these strings would be
                                // misclassified — vanishingly
                                // unlikely, and the consequence is
                                // a -32602 instead of
                                // `exceptionDetails`.)
                                if matches!(
                                    error.message.as_str(),
                                    "Could not find object with given id"
                                        | "functionDeclaration did not evaluate to a function"
                                        | "no JavaScript runtime: no document loaded"
                                        | "promise did not settle after draining jobs"
                                ) || error.message.starts_with("no such target: ")
                                {
                                    return Err((INVALID_PARAMS, error.message));
                                }
                                let details =
                                    js_error_to_exception_details(&error, Some(&outcome.url));
                                let object = json!({
                                    "type": "object",
                                    "subtype": "error",
                                    "description": error.message,
                                });
                                Ok((
                                    json!({
                                        "result": object,
                                        "exceptionDetails": details,
                                    }),
                                    event_texts,
                                ))
                            }
                        }
                    }
                    _ => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // `Runtime.getProperties` (M27 baseline, M31):
            // the object's own (or inherited, when
            // `ownProperties` is false) properties. Playwright's
            // `page.$$` reads an array handle's properties to
            // build element handles — each property whose value
            // is a node carries `subtype: "node"`. Every property
            // carries `enumerable` (M31), decided by the JS
            // engine itself via `Object.keys` — an array's
            // `length` and a `defineProperty` non-enumerable
            // property honestly report `false`; nothing is
            // blanket-marked. `writable` / `configurable` are
            // NOT reported (no descriptor query in Boa 0.22 —
            // see `enumerable_keys` in veyra-js).
            // `accessorPropertiesOnly` accepted-ignored (same
            // reason). A throwing getter fails the whole call.
            "Runtime.getProperties" => {
                let target_id = self.require_target(&session_key)?;
                let (id, realm) = match params.get("objectId").and_then(Value::as_str) {
                    Some(raw) => self.parse_object_id(&session_key, raw)?,
                    None => {
                        return Err((
                            INVALID_PARAMS,
                            "objectId is required".to_string(),
                        ));
                    }
                };
                if let Some(frame_id) = realm.frame_id() {
                    self.check_frame_owner(&session_key, frame_id).await?;
                }
                let own_only = params
                    .get("ownProperties")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let _ = params.get("accessorPropertiesOnly");
                // M190: every result path tags frame-realm
                // objectIds (`f<frame>:<id>`), so a bare id is
                // main-realm only. The M179 fallback walk over
                // frame realms on a main-realm miss could
                // return a different realm's object that
                // happens to share the numeric id — removed.
                let props_result = match realm.frame_id() {
                    Some(frame_id) => {
                        self.state
                            .actor
                            .get_properties_frame(frame_id, realm.world_key(), id, own_only)
                            .await
                    }
                    None => {
                        self.state
                            .actor
                            .get_properties(target_id, realm.world_key(), id, own_only)
                            .await
                    }
                };
                match props_result {
                    Some(Ok(props)) => {
                        let result: Vec<Value> = props
                            .iter()
                            .map(|p| {
                                let mut obj = js_value_to_remote_object(&p.value);
                                Self::tag_realm_object(&mut obj, &realm);
                                if p.is_node {
                                    if let Some(map) = obj.as_object_mut() {
                                        map.insert("subtype".to_string(), json!("node"));
                                    }
                                }
                                json!({ "name": p.name, "value": obj, "enumerable": p.enumerable })
                            })
                            .collect();
                        Ok((json!({ "result": result }), vec![]))
                    }
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // `Runtime.releaseObject` (M27 baseline): drop the
            // `__veyra_refs` entry. Unknown ids are a no-op
            // success — Chrome tolerates releasing a stale
            // handle too.
            "Runtime.releaseObject" => {
                let target_id = self.require_target(&session_key)?;
                let (id, realm) = match params.get("objectId").and_then(Value::as_str) {
                    Some(raw) => self.parse_object_id(&session_key, raw)?,
                    None => {
                        return Err((
                            INVALID_PARAMS,
                            "objectId is required".to_string(),
                        ));
                    }
                };
                if let Some(frame_id) = realm.frame_id() {
                    self.check_frame_owner(&session_key, frame_id).await?;
                    let _ = self
                        .state
                        .actor
                        .release_object_frame(frame_id, realm.world_key(), id)
                        .await;
                    return Ok((json!({}), vec![]));
                }
                // M190: a bare id is main-realm only (frame
                // ids are tagged). The M179 walk releasing the
                // numeric id in every frame realm killed live
                // handles in other realms sharing the id —
                // nested frameLocator click died with
                // `no such handle` after the top frame element
                // was disposed. Removed.
                match self
                    .state
                    .actor
                    .release_object(target_id, realm.world_key(), id)
                    .await
                {
                    Some(()) => Ok((json!({}), vec![])),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Register a script to run before the document's own
            // scripts on every later load (F2 — log-driven:
            // puppeteer's `newPage` REQUIRES this to succeed).
            // The script is stored on the engine and really runs
            // (see `Engine::add_init_script`); the identifier is
            // real and `removeScriptToEvaluateOnNewDocument`
            // removes it. M204 H13/M14: a non-empty `worldName`
            // runs the script in that isolated world (the same
            // sandbox realm `createIsolatedWorld` creates);
            // empty/absent is the main world.
            // `runImmediately: true` (Playwright) also runs the
            // script on the CURRENT document right away (a throw
            // there is a script error, not a command error —
            // Chrome reports it via `Runtime.exceptionThrown`).
            "Page.addScriptToEvaluateOnNewDocument" => {
                // M201 H14: scoped to this session's target
                // (Chrome semantics), owned by this session.
                let target_id = self.require_target(&session_key)?;
                let owner = InitScriptOwner::Session(self.init_owner(&session_key));
                let source = params
                    .get("source")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "missing source".to_string()))?;
                let world_name = params
                    .get("worldName")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let sandbox = if world_name.is_empty() {
                    None
                } else {
                    Some(format!("cdp-world:{world_name}"))
                };
                match self
                    .state
                    .actor
                    .add_init_script(
                        source.to_string(),
                        Some(vec![target_id]),
                        false,
                        sandbox.clone(),
                        owner,
                    )
                    .await
                {
                    Some(identifier) => {
                        let mut extra = vec![];
                        if params
                            .get("runImmediately")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                        {
                            // Only when this message has a target:
                            // without one there is no current
                            // document to run on, and the
                            // registration itself still succeeds.
                            if let Ok(Some(target_id)) =
                                self.session_target(&session_key)
                            {
                                if let Some(outcome) = self
                                    .state
                                    .actor
                                    .evaluate_for(
                                        Consumer::Cdp,
                                        target_id,
                                        source.to_string(),
                                        false,
                                        None,
                                        sandbox,
                                    )
                                    .await
                                {
                                    extra.extend(self.console_event_texts(
                                        &session_key,
                                        &outcome.console_new,
                                    ));
                                    // M96: console first, then the exception events.
                                    extra.extend(self.exception_event_texts(
                                        &session_key,
                                        &outcome.url,
                                        &outcome.script_errors_new,
                                    ));
                                }
                            }
                        }
                        Ok((json!({ "identifier": identifier }), extra))
                    }
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            "Page.removeScriptToEvaluateOnNewDocument" => {
                let identifier = params
                    .get("identifier")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "missing identifier".to_string()))?;
                let owner = InitScriptOwner::Session(self.init_owner(&session_key));
                match self
                    .state
                    .actor
                    .remove_init_script_owned(identifier.to_string(), owner)
                    .await
                {
                    Some(true) => Ok((json!({}), vec![])),
                    Some(false) => Err((
                        INVALID_PARAMS,
                        format!("no script with identifier {identifier}"),
                    )),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Create an isolated world (F2 — log-driven:
            // puppeteer's `newPage` calls this; M204 H13:
            // REAL isolation now). The world is a sandbox
            // realm over the same document (M111 infra): its
            // globals are invisible to the main world and
            // vice versa, the DOM is shared. Each world gets
            // its own execution context id; evaluations route
            // by contextId / world-tagged objectId. Same-name
            // worlds share one realm (Chrome semantics); an
            // unnamed world is a fresh anonymous realm per
            // call. `grantUniveralAccess` (the protocol's own
            // spelling) is accepted: the sandbox realm already
            // has full access to its document's DOM; a child
            // frame's world stays under that frame's policy.
            "Page.createIsolatedWorld" => {
                let target_id = self.require_target(&session_key)?;
                if let Some(v) = params.get("grantUniveralAccess") {
                    if v.as_bool().is_none() {
                        return Err((
                            INVALID_PARAMS,
                            "grantUniveralAccess must be a boolean".to_string(),
                        ));
                    }
                }
                // M179: a child frame id is valid too.
                let mut child_frame: Option<veyra_engine_api::FrameInfo> = None;
                if let Some(frame_id) = params.get("frameId").and_then(Value::as_str) {
                    if frame_id != ServerState::frame_id(target_id) {
                        let frames = self
                            .state
                            .actor
                            .get_frames(target_id)
                            .await
                            .unwrap_or_default();
                        child_frame = frames
                            .into_iter()
                            .find(|f| f.frame_id.to_string() == frame_id);
                        if child_frame.is_none() {
                            return Err((
                                INVALID_PARAMS,
                                format!("no frame with id {frame_id}"),
                            ));
                        }
                    }
                }
                let world_name = params
                    .get("worldName")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                // Get-or-create the session's WorldCtx and
                // ensure the engine realm exists now, so a
                // world that cannot be created errors here
                // instead of at first evaluate.
                let world = match &child_frame {
                    Some(frame) => {
                        let name = if world_name.is_empty() {
                            format!("#{}\u{1}anon", next_context_id())
                        } else {
                            world_name.clone()
                        };
                        match self
                            .state
                            .actor
                            .ensure_frame_world(frame.frame_id, name.clone())
                            .await
                        {
                            Some(Ok(key)) => {
                                let session = self.session_mut(&session_key).ok_or((
                                    INVALID_PARAMS,
                                    "this method requires an attached target session"
                                        .to_string(),
                                ))?;
                                if world_name.is_empty() {
                                    let w = WorldCtx {
                                        name: world_name.clone(),
                                        context_id: next_context_id(),
                                        key,
                                    };
                                    session
                                        .frame_worlds
                                        .entry(frame.frame_id)
                                        .or_default()
                                        .push(w.clone());
                                    w
                                } else {
                                    session.frame_world_ctx(frame.frame_id, &world_name)
                                }
                            }
                            Some(Err(message)) => {
                                return Err((INVALID_PARAMS, message));
                            }
                            None => {
                                return Err((
                                    INVALID_REQUEST,
                                    "DevTools server is shutting down".to_string(),
                                ));
                            }
                        }
                    }
                    None => {
                        let existing = if world_name.is_empty() {
                            None
                        } else {
                            self.session(&session_key).and_then(|session| {
                                session
                                    .worlds
                                    .iter()
                                    .find(|w| w.name == world_name)
                                    .cloned()
                            })
                        };
                        match existing {
                            Some(w) => w,
                            None => {
                                let context_id = next_context_id();
                                let key = if world_name.is_empty() {
                                    format!("cdp-world:#{context_id}")
                                } else {
                                    format!("cdp-world:{world_name}")
                                };
                                match self
                                    .state
                                    .actor
                                    .ensure_world(target_id, key.clone())
                                    .await
                                {
                                    Some(Ok(())) => {
                                        let w = WorldCtx {
                                            name: world_name.clone(),
                                            context_id,
                                            key,
                                        };
                                        if let Some(session) =
                                            self.session_mut(&session_key)
                                        {
                                            session.worlds.push(w.clone());
                                        }
                                        w
                                    }
                                    Some(Err(message)) => {
                                        return Err((INVALID_PARAMS, message));
                                    }
                                    None => {
                                        return Err((
                                            INVALID_REQUEST,
                                            "DevTools server is shutting down"
                                                .to_string(),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                };
                // The client keys the utility world on the
                // `Runtime.executionContextCreated` event's
                // `name` (Playwright waits for it before any
                // `evaluate` in that world), so the event is
                // emitted AFTER the response, with this world's
                // name and the frame id.
                let (origin, event_frame_id) = match &child_frame {
                    Some(frame) => (origin_of(&frame.url), frame.frame_id.to_string()),
                    None => {
                        let origin = match self.state.actor.get_target(target_id).await {
                            Some(Some(info)) => origin_of(&info.url),
                            _ => String::new(),
                        };
                        (origin, ServerState::frame_id(target_id))
                    }
                };
                let event_params = json!({
                        "context": {
                            "id": world.context_id,
                            "origin": origin,
                            "name": world_name,
                            "auxData": {
                                "isDefault": false,
                                "type": "isolated",
                                "frameId": event_frame_id,
                            },
                        },
                    });
                let event = match &session_key {
                    SessionKey::Named(sid) => CdpEvent::for_session(
                        "Runtime.executionContextCreated",
                        sid,
                        event_params,
                    ),
                    _ => CdpEvent::new("Runtime.executionContextCreated", event_params),
                };
                Ok((
                    json!({ "executionContextId": world.context_id }),
                    vec![event.to_text()],
                ))
            }
            // Emulation domain (F2 — log-driven: the plan's
            // predicted caveat). `setDeviceMetricsOverride` maps
            // HONESTLY onto `Engine::resize`: the engine really
            // does re-layout at the new viewport (media queries
            // re-evaluate, M12). `width: 0` / `height: 0` clears
            // the override (Chrome's convention) back to the
            // engine's default viewport, 800x600.
            // `deviceScaleFactor` must be 1 (or absent): the
            // engine rasterizes at 1x and has no scale concept —
            // anything else is an error, not a silently ignored
            // scale. `mobile: true` is an error (no mobile
            // emulation). Screen-geometry extras
            // (`screenWidth`, `screenHeight`, `positionX`,
            // `positionY`, `displayFeature`, `screenOrientation`)
            // are accepted and ignored: the engine has no screen,
            // only a viewport, and they do not change layout.
            "Emulation.setDeviceMetricsOverride" => {
                let width = params
                    .get("width")
                    .and_then(Value::as_u64)
                    .ok_or((INVALID_PARAMS, "missing width".to_string()))?;
                let height = params
                    .get("height")
                    .and_then(Value::as_u64)
                    .ok_or((INVALID_PARAMS, "missing height".to_string()))?;
                // M215: deviceScaleFactor is real DPR emulation.
                let scale = params.get("deviceScaleFactor").and_then(Value::as_f64).unwrap_or(1.0);
                if !(scale > 0.0) {
                    return Err((INVALID_PARAMS, "deviceScaleFactor must be positive".to_string()));
                }
                if params
                    .get("mobile")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    return Err((
                        INVALID_PARAMS,
                        "mobile emulation is not supported".to_string(),
                    ));
                }
                let (width, height) = if width == 0 || height == 0 {
                    (800.0, 600.0)
                } else {
                    (width as f32, height as f32)
                };
                let _ = self.state.actor.set_device_pixel_ratio(scale as f32).await;
                match self.state.actor.resize(width, height).await {
                    Some(()) => Ok((json!({}), vec![])),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Clear the metrics override: back to the engine's
            // default viewport, 800x600 (there is no window whose
            // size to restore — the server is headless).
            "Emulation.clearDeviceMetricsOverride" => {
                let _ = self.state.actor.set_device_pixel_ratio(1.0).await;
                match self.state.actor.resize(800.0, 600.0).await {
                    Some(()) => Ok((json!({}), vec![])),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Touch emulation (M40): `enabled: true` stores the
            // emulated touch state engine-side
            // (`navigator.maxTouchPoints` becomes
            // `maxTouchPoints.unwrap_or(1)`); `enabled: false`
            // stores 0. This is the arm the driver's
            // `hasTouch: true` context init awaits — it MUST reply
            // `{}` for `enabled: true`, or the context fails to
            // form. (Before M40 this arm errored on `enabled:
            // true` — "touch emulation is not supported".)
            "Emulation.setTouchEmulationEnabled" => {
                let enabled = params
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let max_touch_points = params
                    .get("maxTouchPoints")
                    .and_then(Value::as_u64)
                    .map(|n| n as u32);
                // M41: per tab — the emulation lands on the
                // SESSION's target, so toggling it on one page
                // never leaks into another tab's
                // `navigator.maxTouchPoints`.
                let target_id = self.require_target(&session_key)?;
                match self
                    .state
                    .actor
                    .set_touch_emulation(target_id, enabled, max_touch_points)
                    .await
                {
                    Some(()) => Ok((json!({}), vec![])),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // `Emulation.setTimezoneOverride` (M147): move
            // the target's `Date` to an IANA zone. `timezoneId`
            // is required; `""` clears the override (Chrome
            // semantics). A name that does not load from the
            // zoneinfo database is `-32602` — never a silently
            // ignored emulation.
            "Emulation.setTimezoneOverride" => {
                let timezone_id = params
                    .get("timezoneId")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "missing timezoneId".to_string()))?;
                let timezone = if timezone_id.is_empty() {
                    None
                } else {
                    match veyra_core::timezone::load_zone(timezone_id) {
                        Ok(_) => Some(timezone_id.to_string()),
                        Err(e) => return Err((INVALID_PARAMS, e)),
                    }
                };
                // M147: per tab — the override lands on the
                // SESSION's target, so setting it on one page
                // never leaks into another tab's `Date`.
                let target_id = self.require_target(&session_key)?;
                self.state.set_timezone_override(target_id, timezone.clone());
                match self
                    .state
                    .actor
                    .set_timezone_override(target_id, timezone)
                    .await
                {
                    Some(()) => Ok((json!({}), vec![])),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // `Emulation.setFocusEmulationEnabled` (M204 M14):
            // Veyra's single page is always focused
            // (`document.hasFocus()` is always true), so both
            // values describe the real state — `true` emulates
            // the focus that already holds, `false` is the
            // natural focus. The type is validated.
            "Emulation.setFocusEmulationEnabled" => {
                match params.get("enabled") {
                    Some(Value::Bool(_)) => Ok((json!({}), vec![])),
                    _ => Err((
                        INVALID_PARAMS,
                        "enabled must be a boolean".to_string(),
                    )),
                }
            }
            // `Emulation.setEmulatedMedia` (log-driven:
            // Playwright's page init calls it with all four
            // features). `prefers-color-scheme` is implemented
            // FOR REAL (M21): the engine evaluates it in the
            // media query evaluator (default Light) and this
            // command switches it, marking styles dirty so the
            // next layout recomputes. An empty value (`""`) is
            // Playwright's "no override" — accepted, changes
            // nothing. The other features
            // (`prefers-reduced-motion`, `forced-colors`,
            // `prefers-contrast`) have no engine counterpart: a
            // non-empty value is an error, never a silently
            // ignored emulation. The top-level `media` type is
            // accepted when empty or `screen`; `print` (or any
            // other type) is an error — the engine never applies
            // print stylesheets.
            "Emulation.setEmulatedMedia" => {
                if let Some(media) = params.get("media").and_then(Value::as_str) {
                    if !media.is_empty() && media != "screen" {
                        return Err((
                            INVALID_PARAMS,
                            format!("emulated media type not supported: {media}"),
                        ));
                    }
                }
                let features = params
                    .get("features")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut scheme: Option<ColorScheme> = None;
                let mut reduced_motion: Option<ReducedMotion> = None;
                for feature in &features {
                    let name = feature
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let value = feature
                        .get("value")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    // Empty value = no override: nothing to do.
                    if value.is_empty() {
                        continue;
                    }
                    match name {
                        "prefers-color-scheme" => match value {
                            "light" => scheme = Some(ColorScheme::Light),
                            "dark" => scheme = Some(ColorScheme::Dark),
                            _ => {
                                return Err((
                                    INVALID_PARAMS,
                                    format!(
                                        "emulated media value not supported: \
                                         prefers-color-scheme: {value}"
                                    ),
                                ));
                            }
                        },
                        "prefers-reduced-motion" => match value {
                            "reduce" => reduced_motion = Some(ReducedMotion::Reduce),
                            "no-preference" => {
                                reduced_motion = Some(ReducedMotion::NoPreference)
                            }
                            _ => {
                                return Err((
                                    INVALID_PARAMS,
                                    format!(
                                        "emulated media value not supported: \
                                         prefers-reduced-motion: {value}"
                                    ),
                                ));
                            }
                        },
                        // `forced-colors` and `prefers-contrast`
                        // have no engine counterpart, but their
                        // "off" values are already the engine's
                        // behaviour (author colors are rendered
                        // as-is; no contrast adjustment exists),
                        // so they are accepted vacuously. Any
                        // other value is an error — the engine
                        // cannot force colors or adjust contrast.
                        "forced-colors" if value == "none" => {}
                        "prefers-contrast" if value == "no-preference" => {}
                        _ => {
                            return Err((
                                INVALID_PARAMS,
                                format!("emulated media feature not supported: {name}"),
                            ));
                        }
                    }
                }
                if let Some(scheme) = scheme {
                    if self
                        .state
                        .actor
                        .set_color_scheme(scheme)
                        .await
                        .is_none()
                    {
                        return Err((
                            INVALID_REQUEST,
                            "DevTools server is shutting down".to_string(),
                        ));
                    }
                }
                if let Some(preference) = reduced_motion {
                    if self
                        .state
                        .actor
                        .set_reduced_motion(preference)
                        .await
                        .is_none()
                    {
                        return Err((
                            INVALID_REQUEST,
                            "DevTools server is shutting down".to_string(),
                        ));
                    }
                }
                Ok((json!({}), vec![]))
            }
            // `Inspector.enable` / `disable` (log-driven:
            // Playwright's page init calls it). Accept-only, like
            // the other enables: M21 emits no Inspector events
            // (no `targetCrashed`, no debugger), so enabling
            // records the interest and nothing arrives.
            "Inspector.enable" | "Inspector.disable" => Ok((json!({}), vec![])),
            // Network domain (M39): `enable`/`disable` only
            // record the client's interest on this session —
            // events go to sessions that enabled Network (see
            // `event_texts`). Any params are accepted and
            // ignored (Chrome's `enable` takes optional
            // `maxTotalBufferSize` / `maxResourceBufferSize`,
            // which Veyra does not enforce — the body store has
            // its own 32 MiB cap, see `network.rs`).
            "Network.enable" => {
                self.require_target(&session_key)?;
                if let Some(session) = self.session_mut(&session_key) {
                    session.network_enabled = true;
                }
                Ok((json!({}), vec![]))
            }
            "Network.disable" => {
                self.require_target(&session_key)?;
                if let Some(session) = self.session_mut(&session_key) {
                    session.network_enabled = false;
                }
                Ok((json!({}), vec![]))
            }
            // Fetch domain (M50): request interception.
            // `enable` arms the target (refcounted on the actor:
            // the engine installs the hook for the NEXT
            // navigation) and records this session's patterns;
            // `disable` / the three answer actions go through
            // `dispatch_fetch_action` (shared with the inline
            // path in `await_with_live_events`).
            "Fetch.enable" => {
                let target_id = self.require_target(&session_key)?;
                // M146: `handleAuthRequests` arms the auth stage
                // on this session — `Fetch.authRequired` events
                // go to sessions with the flag (see the
                // `AuthPaused` arm in `event_texts`). Default
                // false; a missing or non-bool value means off.
                let handle_auth = params
                    .get("handleAuthRequests")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let mut patterns = vec![];
                if let Some(list) = params.get("patterns") {
                    let list = list.as_array().ok_or((
                        INVALID_PARAMS,
                        "patterns must be an array".to_string(),
                    ))?;
                    for entry in list {
                        let stage = entry
                            .get("requestStage")
                            .and_then(Value::as_str)
                            .unwrap_or("Request");
                        if stage != "Request" {
                            // Response-stage pausing is an honest
                            // error: the synchronous engine cannot
                            // pause a response (Playwright only
                            // ever sends "Request").
                            return Err((
                                INVALID_PARAMS,
                                format!(
                                    "requestStage not supported: {stage} (only \"Request\")"
                                ),
                            ));
                        }
                        let pattern = entry.get("urlPattern").and_then(Value::as_str).ok_or(
                            (INVALID_PARAMS, "patterns need a urlPattern".to_string()),
                        )?;
                        patterns.push(pattern.to_string());
                    }
                }
                if let Some(session) = self.session_mut(&session_key) {
                    let was_enabled = session.fetch_enabled;
                    let was_auth = session.fetch_handle_auth;
                    session.fetch_enabled = true;
                    session.fetch_patterns = patterns;
                    session.fetch_handle_auth = handle_auth;
                    // Refcount: only the 0→1 transition arms the
                    // target; a re-enable only replaces patterns.
                    if !was_enabled {
                        self.state.actor.set_interception_enabled(target_id, true);
                    }
                    // M146: the auth refcount follows the FLAG's
                    // transitions, not Fetch's — a session can
                    // re-enable with a different flag value.
                    if handle_auth && !was_auth {
                        self.state.set_auth_enabled(target_id, true);
                    } else if !handle_auth && was_auth {
                        self.state.set_auth_enabled(target_id, false);
                    }
                }
                // M165 D4: the matcher rides the same transition
                // — a re-enable with different patterns or a
                // different auth flag re-registers (register
                // replaces, never stacks).
                self.register_pause_matcher(&session_key);
                Ok((json!({}), vec![]))
            }
            "Fetch.continueRequest" | "Fetch.fulfillRequest" | "Fetch.failRequest"
            | "Fetch.continueWithAuth" | "Fetch.disable" => {
                let result = self.dispatch_fetch_action(method, params, &session_key)?;
                Ok((result, vec![]))
            }
            // `Network.setCacheDisabled` (M50): REAL — a
            // per-tab flag in the engine (cache read AND write
            // are skipped while set). Playwright sends this
            // with `Fetch.enable` on route setup, and
            // `clearCache()` sends true → false around
            // `clearBrowserCache` on storage-state restore.
            // M218: offline emulation tier 1. Latency/throughput
            // throttling not modeled (accepted, ignored).
            "Network.emulateNetworkConditions" | "Network.emulateNetworkConditionsByRule" | "Network.overrideNetworkState" => {
                let target_id = self.require_target(&session_key)?;
                let offline = if method.ends_with("ByRule") {
                    params.get("matchedNetworkConditions").and_then(Value::as_array)
                        .and_then(|a| a.first()).and_then(|c| c.get("offline"))
                        .and_then(Value::as_bool).unwrap_or(false)
                } else {
                    match params.get("offline") {
                        Some(Value::Bool(b)) => *b,
                        _ => return Err((INVALID_PARAMS, "offline must be a boolean".to_string())),
                    }
                };
                match self.state.actor.set_offline(target_id, offline).await {
                    Some(()) => Ok((json!({}), vec![])),
                    None => Err((INVALID_REQUEST, "DevTools server is shutting down".to_string())),
                }
            }
            "Network.setCacheDisabled" => {
                let target_id = self.require_target(&session_key)?;
                let disabled = params
                    .get("cacheDisabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                match self
                    .state
                    .actor
                    .set_cache_disabled(target_id, disabled)
                    .await
                {
                    Some(()) => Ok((json!({}), vec![])),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // `Network.clearBrowserCache` (M50): clears the
            // tab's browser-context HTTP cache (cookies
            // untouched).
            "Network.clearBrowserCache" => {
                let target_id = self.require_target(&session_key)?;
                match self.state.actor.clear_browser_cache(target_id).await {
                    Some(()) => Ok((json!({}), vec![])),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // `Network.setBypassServiceWorker` (M42 finding F1):
            // Playwright sends it during session init for its
            // internal "storage state" page (`storageState()`
            // reads cookies/origins through such a page).
            // Veyra has NO service workers at all — no
            // registration, no fetch interception — so bypassing
            // them is vacuously true: there is nothing to bypass.
            // Accepting it with `{}` is the honest state, in the
            // same class as `Browser.setDownloadBehavior` above.
            // Real service-worker support is a follow-up
            // (Phase 8).
            "Network.setBypassServiceWorker" => {
                // M204 M14: both values are vacuously true (no
                // service workers exist to bypass or not); the
                // type is validated.
                match params.get("bypass") {
                    Some(Value::Bool(_)) => Ok((json!({}), vec![])),
                    _ => Err((
                        INVALID_PARAMS,
                        "bypass must be a boolean".to_string(),
                    )),
                }
            }
            // The retained body of a request, from the engine's
            // network log (M39). Works without `Network.enable`
            // (Chrome also serves it then). Errors honestly:
            // unknown request id / body not retained.
            "Network.getResponseBody" => {
                let target_id = self.require_target(&session_key)?;
                let request_id = match params.get("requestId").and_then(Value::as_str) {
                    Some(id) => id.to_string(),
                    None => {
                        return Err((
                            INVALID_PARAMS,
                            "requestId is required".to_string(),
                        ));
                    }
                };
                match self
                    .state
                    .actor
                    .get_response_body(target_id, request_id)
                    .await
                {
                    Some(Some(Ok((body, base64_encoded)))) => Ok((
                        json!({ "body": body, "base64Encoded": base64_encoded }),
                        vec![],
                    )),
                    Some(Some(Err(message))) => Err((INVALID_PARAMS, message)),
                    Some(None) => Err((INVALID_PARAMS, "no such target".to_string())),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // Storage domain (M42): per-context cookies. The
            // `browserContextId` defaults to `"default"` when
            // absent (Chrome's behaviour); an unknown id is an
            // honest `-32602` from the engine. `Storage.getCookies`
            // returns the whole context jar — the Playwright
            // driver filters client-side (`filterCookies`).
            "Storage.getCookies" => {
                let context_id = params
                    .get("browserContextId")
                    .and_then(Value::as_str)
                    .unwrap_or("default");
                match self
                    .state
                    .actor
                    .get_cookies(context_id.to_string())
                    .await
                {
                    Some(Ok(cookies)) => Ok((
                        json!({
                            "cookies": cookies
                                .iter()
                                .map(cdp_cookie_json)
                                .collect::<Vec<_>>(),
                        }),
                        vec![],
                    )),
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // `Storage.setCookies` (M42): ATOMIC — one invalid
            // cookie fails the whole call with `-32602` and
            // nothing is set (Veyra's choice, recorded in
            // CONTEXT_ISOLATION_EVALUATION.md; Chrome sets the
            // valid ones and replies `success: false`). The
            // `expires: 0` delete the driver uses for filtered
            // `clearCookies` is honoured by the jar.
            "Storage.setCookies" => {
                let context_id = params
                    .get("browserContextId")
                    .and_then(Value::as_str)
                    .unwrap_or("default");
                let cookies = parse_cdp_set_cookies(params)?;
                match self
                    .state
                    .actor
                    .set_cookies(context_id.to_string(), cookies)
                    .await
                {
                    Some(Ok(())) => Ok((json!({ "success": true }), vec![])),
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // `Storage.clearCookies` (M42): empty the context's
            // jar. (A filtered clear is NOT this call — the
            // driver implements it via `addCookies` with
            // `expires: 0`, i.e. `setCookies` above.)
            "Storage.clearCookies" => {
                let context_id = params
                    .get("browserContextId")
                    .and_then(Value::as_str)
                    .unwrap_or("default");
                match self
                    .state
                    .actor
                    .clear_cookies(context_id.to_string())
                    .await
                {
                    Some(Ok(())) => Ok((json!({}), vec![])),
                    Some(Err(message)) => Err((INVALID_PARAMS, message)),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            // M204 M13: Log / Performance are real now.
            // Audits.enable is accepted: Puppeteer CDP enables
            // it in FrameManager.initialize and erroring breaks
            // newPage; no issues are detected, so no
            // issueAdded events is the truthful stream.
            // WebMCP has no such client requirement and errors
            // honestly (no tool registry exists).
            "Log.enable" => {
                self.require_target(&session_key)?;
                if let Some(session) = self.session_mut(&session_key) {
                    session.log_enabled = true;
                }
                Ok((json!({}), vec![]))
            }
            "Log.disable" => {
                if let Some(session) = self.session_mut(&session_key) {
                    session.log_enabled = false;
                }
                Ok((json!({}), vec![]))
            }
            "Log.clear" => Ok((json!({}), vec![])),
            "Performance.enable" => {
                let target_id = self.require_target(&session_key)?;
                if let Some(session) = self.session_mut(&session_key) {
                    session.performance_enabled = true;
                }
                let extra = match self
                    .state
                    .actor
                    .performance_metrics(target_id)
                    .await
                {
                    Some(metrics) => {
                        vec![self.performance_metrics_text(&session_key, metrics)]
                    }
                    None => vec![],
                };
                Ok((json!({}), extra))
            }
            // M273 extension: opt-in rendering policy per context.
            "Veyra.setRenderingMode" => {
                let ctx = params.get("browserContextId").and_then(Value::as_str).unwrap_or("default").to_string();
                let mode_str = params.get("mode").and_then(Value::as_str).unwrap_or("");
                let mode = match veyra_engine_api::RenderingMode::parse(mode_str) {
                    Ok(m) => m,
                    Err(e) => return Err((INVALID_PARAMS, e)),
                };
                match self.state.actor.set_rendering_mode(ctx, mode).await {
                    Some(Ok(())) => Ok((json!({}), vec![])),
                    Some(Err(e)) => Err((INVALID_PARAMS, e)),
                    None => Err((INVALID_REQUEST, "DevTools server is shutting down".to_string())),
                }
            }
            // M274 extension: embed facade surface.
            "Veyra.getEmbedFacade" => {
                Ok((json!({"version": veyra_engine_api::embed::Embed::version(),
                    "methods": veyra_engine_api::embed::EMBED_METHODS}), vec![]))
            }
            "Performance.disable" => {
                if let Some(session) = self.session_mut(&session_key) {
                    session.performance_enabled = false;
                }
                Ok((json!({}), vec![]))
            }
            "Performance.getMetrics" => {
                let target_id = self.require_target(&session_key)?;
                match self
                    .state
                    .actor
                    .performance_metrics(target_id)
                    .await
                {
                    Some(metrics) => Ok((
                        json!({ "metrics": self.performance_metrics_json(metrics) }),
                        vec![],
                    )),
                    None => Err((
                        INVALID_REQUEST,
                        "DevTools server is shutting down".to_string(),
                    )),
                }
            }
            "Performance.setTimeDomain" => {
                match params.get("timeDomain").and_then(Value::as_str) {
                    Some("timeTicks") | None => Ok((json!({}), vec![])),
                    Some(other) => Err((
                        INVALID_PARAMS,
                        format!("time domain {other} is not supported"),
                    )),
                }
            }
            "Audits.enable" => Ok((json!({}), vec![])),
            "WebMCP.enable" => Err((
                METHOD_NOT_FOUND,
                format!("{method} is not supported: no such event stream"),
            )),
            "Audits.disable" | "WebMCP.disable" => Ok((json!({}), vec![])),
            _ => Err((METHOD_NOT_FOUND, "Method not found".to_string())),
        }
    }

    /// Texts for a session's existing contexts: one
    /// `executionContextCreated` for the main world, then one
    /// per isolated world the session created (M130: the
    /// `Runtime.enable` replay — created-only, the contexts
    /// still exist, so no `destroyed` is emitted for them).
    /// `session_id` is `None` for the default page session
    /// (events without a session id) and `Some` for a named
    /// session (flat mode: the events carry the session id).
    fn context_created_texts(
        session_id: Option<&str>,
        session: &Session,
        target_id: u64,
        url: &str,
    ) -> Vec<String> {
        let frame_id = ServerState::frame_id(target_id);
        let origin = origin_of(url);
        let created = |id: u32, name: &str, is_default: bool, world_type: &str| -> String {
            let params = json!({
                "context": {
                    "id": id,
                    "origin": origin,
                    "name": name,
                    "auxData": {
                        "isDefault": is_default,
                        "type": world_type,
                        "frameId": frame_id,
                    },
                },
            });
            match session_id {
                Some(sid) => {
                    CdpEvent::for_session("Runtime.executionContextCreated", sid, params)
                        .to_text()
                }
                None => CdpEvent::new("Runtime.executionContextCreated", params).to_text(),
            }
        };
        let mut out = vec![created(session.context_id, "", true, "default")];
        for world in &session.worlds {
            out.push(created(world.context_id, &world.name, false, "isolated"));
        }
        out
    }

    /// Texts for one session whose document was replaced by a
    /// navigation: `executionContextDestroyed` for the old
    /// context, then `executionContextCreated` for the new main
    /// world and for each isolated world the session created.
    /// `session_id` is `None` for the default page session
    /// (events without a session id) and `Some` for a named
    /// session (flat mode: the events carry the session id).
    fn context_recreated_texts(
        session_id: Option<&str>,
        session: &Session,
        target_id: u64,
        url: &str,
    ) -> Vec<String> {
        let destroyed = |id: u32| -> String {
            match session_id {
                Some(sid) => CdpEvent::for_session(
                    "Runtime.executionContextDestroyed",
                    sid,
                    json!({ "executionContextId": id }),
                )
                .to_text(),
                None => CdpEvent::new(
                    "Runtime.executionContextDestroyed",
                    json!({ "executionContextId": id }),
                )
                .to_text(),
            }
        };
        let mut out = vec![destroyed(session.context_id)];
        for world in &session.worlds {
            out.push(destroyed(world.context_id));
        }
        out.extend(Self::context_created_texts(
            session_id, session, target_id, url,
        ));
        out
    }

    /// The `Target.targetCreated` + auto-attach texts for a
    /// new target (M120): the shared body of the `Created`
    /// and `WorkerCreated` arms — a worker target is created
    /// exactly like a page target (discovery-gated
    /// `targetCreated`, auto-attach when the connection asked
    /// for it, `Runtime.executionContextCreated` from
    /// `attach_session`).
    fn created_texts(&mut self, target: TargetInfo) -> Vec<String> {
        let mut out = vec![];
        if self.discover {
            out.push(
                CdpEvent::new(
                    "Target.targetCreated",
                    json!({ "targetInfo": target }),
                )
                .to_text(),
            );
        }
        if self.auto_attach && (target.kind == "page" || target.kind == "worker") {
            let target_id: u64 = target.target_id.parse().unwrap_or(0);
            if !self
                .sessions
                .values()
                .any(|s| s.target_id == Some(target_id))
            {
                let (session_id, mut texts) = self.attach_session(target_id, &target);
                let mut attached = target.clone();
                attached.attached = true;
                out.push(
                    CdpEvent::new(
                        "Target.attachedToTarget",
                        json!({
                            "sessionId": session_id,
                            "targetInfo": attached,
                            "waitingForDebugger": false,
                        }),
                    )
                    .to_text(),
                );
                out.append(&mut texts);
            }
        }
        out
    }

    /// The `Target.targetCreated` + auto-attach texts for a
    /// new WORKER target (M120): like `created_texts`, but
    /// the `Target.attachedToTarget` goes to the OWNING
    /// page's session(s), not the browser session — Chrome
    /// delivers a worker attach to the page session whose
    /// auto-attach covers it (Playwright's frame session
    /// listens there; its browser session never sees the
    /// worker). When the owning page has no session on this
    /// connection, the attach falls back to the
    /// browser-session shape, so a raw client holding only
    /// the browser session still sees it. The owning tab id
    /// is recorded in `worker_parents` for the detach path.
    fn worker_created_texts(&mut self, target: TargetInfo, tab_id: u64) -> Vec<String> {
        let mut out = vec![];
        if self.discover {
            out.push(
                CdpEvent::new(
                    "Target.targetCreated",
                    json!({ "targetInfo": target }),
                )
                .to_text(),
            );
        }
        if self.auto_attach {
            let worker_target_id: u64 = target.target_id.parse().unwrap_or(0);
            if !self
                .sessions
                .values()
                .any(|s| s.target_id == Some(worker_target_id))
            {
                let (session_id, mut texts) = self.attach_session(worker_target_id, &target);
                let mut attached = target.clone();
                attached.attached = true;
                // The page sessions of the owning tab (the
                // frame session in Playwright's case); the
                // default session of a direct page connection
                // is covered by the fallback below (its
                // events carry no session id, and the WS IS
                // its session).
                let page_sessions: Vec<String> = self
                    .sessions
                    .iter()
                    .filter(|(_, s)| s.target_id == Some(tab_id) && !s.is_worker)
                    .map(|(id, _)| id.clone())
                    .collect();
                if page_sessions.is_empty() {
                    out.push(
                        CdpEvent::new(
                            "Target.attachedToTarget",
                            json!({
                                "sessionId": session_id,
                                "targetInfo": attached,
                                "waitingForDebugger": false,
                            }),
                        )
                        .to_text(),
                    );
                } else {
                    for page_sid in &page_sessions {
                        out.push(
                            CdpEvent::for_session(
                                "Target.attachedToTarget",
                                page_sid,
                                json!({
                                    "sessionId": session_id,
                                    "targetInfo": attached,
                                    "waitingForDebugger": false,
                                }),
                            )
                            .to_text(),
                        );
                    }
                }
                out.append(&mut texts);
                self.worker_parents.insert(worker_target_id, tab_id);
            }
        }
        out
    }

    /// Turn a broadcast `TargetEvent` into the outbound texts
    /// this connection should send. Target-domain events only go
    /// to connections with discovery on; `LoadFired` only goes to
    /// sessions that enabled Page.
    fn event_texts(&mut self, event: TargetEvent) -> Vec<String> {
        let mut out = vec![];
        match event {
            TargetEvent::Created { target } => {
                out.append(&mut self.created_texts(target));
            }
            // M214: CDP file chooser — only to Page-enabled
            // sessions on the target that intercept.
            TargetEvent::FileChooserOpened {
                target_id,
                frame_id,
                object_id,
                backend_node_id,
                multiple,
                ..
            } => {
                let frame_id_str = frame_id
                    .map(|f| f.to_string())
                    .unwrap_or_else(|| ServerState::frame_id(target_id));
                let object_id_str = match frame_id {
                    Some(f) => format!("f{f}:{object_id}"),
                    None => object_id.to_string(),
                };
                let params = json!({
                    "frameId": frame_id_str,
                    "mode": if multiple { "selectMultiple" } else { "selectSingle" },
                    "backendNodeId": backend_node_id,
                    "element": {
                        "type": "object",
                        "subtype": "node",
                        "className": "HTMLInputElement",
                        "description": "input",
                        "objectId": object_id_str,
                    },
                });
                for (_, sess) in self.sessions.iter_mut() {
                    if sess.target_id == Some(target_id) && sess.intercept_file_chooser {
                        sess.pending_file_chooser = Some((frame_id, backend_node_id));
                    }
                }
                if let Some(sess) = self.default_session.as_mut() {
                    if sess.target_id == Some(target_id) && sess.intercept_file_chooser {
                        sess.pending_file_chooser = Some((frame_id, backend_node_id));
                    }
                }
                let targets: Vec<Option<String>> = self
                    .sessions
                    .iter()
                    .filter(|(_, s)| {
                        s.target_id == Some(target_id)
                            && s.page_enabled
                            && s.intercept_file_chooser
                    })
                    .map(|(id, _)| Some(id.clone()))
                    .chain(
                        self.default_session
                            .iter()
                            .filter(|s| {
                                s.target_id == Some(target_id)
                                    && s.page_enabled
                                    && s.intercept_file_chooser
                            })
                            .map(|_| None),
                    )
                    .collect();
                for sid in targets {
                    let event = match &sid {
                        Some(id) => CdpEvent::for_session(
                            "Page.fileChooserOpened",
                            id,
                            params.clone(),
                        ),
                        None => CdpEvent::new("Page.fileChooserOpened", params.clone()),
                    };
                    out.push(event.to_text());
                }
            }
            TargetEvent::WorkerCreated {
                target_id,
                tab_id,
                url,
                browser_context_id,
                ..
            } => {
                let target = TargetInfo::worker(target_id, url, false, &browser_context_id);
                out.append(&mut self.worker_created_texts(target, tab_id));
            }
            TargetEvent::Destroyed { target_id } | TargetEvent::WorkerDestroyed { target_id } => {
                if self.discover {
                    out.push(
                        CdpEvent::new(
                            "Target.targetDestroyed",
                            json!({ "targetId": target_id.to_string() }),
                        )
                        .to_text(),
                    );
                }
                // Every session on the dead target dies with it.
                // M50: a dead session must not leave the engine
                // thread blocked in a hook — resolve its pauses
                // to Continue, and drop its Fetch-enable
                // refcount, before removing it.
                // M120: a dead WORKER's owning tab (from
                // `worker_parents`) — its page session(s) get a
                // session-scoped `detachedFromTarget` copy, the
                // mirror of the attach routing (Playwright's
                // frame session removes the worker from there).
                // M147: the dead target's timezone override dies
                // with it (its `TabJs` is gone too).
                self.state.set_timezone_override(target_id, None);
                let worker_tab =
                    if matches!(event, TargetEvent::WorkerDestroyed { .. }) {
                        self.worker_parents.remove(&target_id)
                    } else {
                        None
                    };
                let worker_page_sessions: Vec<String> = match worker_tab {
                    Some(tab) => self
                        .sessions
                        .iter()
                        .filter(|(_, s)| s.target_id == Some(tab) && !s.is_worker)
                        .map(|(id, _)| id.clone())
                        .collect(),
                    None => Vec::new(),
                };
                let dead: Vec<(String, u32, bool, bool)> = self
                    .sessions
                    .iter()
                    .filter(|(_, s)| s.target_id == Some(target_id))
                    .map(|(id, s)| (id.clone(), s.context_id, s.fetch_enabled, s.fetch_handle_auth))
                    .collect();
                for (session_id, context_id, was_fetch, was_auth) in dead {
                    if was_fetch {
                        // M165 D4: matcher rides the refcount transition.
                        self.state.actor.unregister_pause_matcher(
                            target_id,
                            PauseSide::Cdp,
                            &context_id.to_string(),
                        );
                        self.state
                            .actor
                            .set_interception_enabled(target_id, false);
                    }
                    if was_auth {
                        self.state.set_auth_enabled(target_id, false);
                    }
                    if let Some(mut session) = self.sessions.remove(&session_id) {
                        session.resolve_pending_to_continue();
                    }
                    {
                        let actor = self.state.actor.clone();
                        let owner = format!("cdp-{session_id}");
                        tokio::spawn(async move {
                            let _ = actor.remove_init_scripts_of_session(owner).await;
                        });
                    }
                    out.push(
                        CdpEvent::for_session(
                            "Runtime.executionContextDestroyed",
                            &session_id,
                            json!({ "executionContextId": context_id }),
                        )
                        .to_text(),
                    );
                    out.push(
                        CdpEvent::new(
                            "Target.detachedFromTarget",
                            json!({
                                "sessionId": session_id,
                                "targetId": target_id.to_string(),
                            }),
                        )
                        .to_text(),
                    );
                    for page_sid in &worker_page_sessions {
                        out.push(
                            CdpEvent::for_session(
                                "Target.detachedFromTarget",
                                page_sid,
                                json!({
                                    "sessionId": session_id,
                                    "targetId": target_id.to_string(),
                                }),
                            )
                            .to_text(),
                        );
                    }
                }
                if let Some(session) = &mut self.default_session {
                    if session.target_id == Some(target_id) {
                        if session.fetch_enabled {
                            // M165 D4: matcher rides the refcount transition.
                            let context_id = session.context_id;
                            self.state.actor.unregister_pause_matcher(
                                target_id,
                                PauseSide::Cdp,
                                &context_id.to_string(),
                            );
                            self.state
                                .actor
                                .set_interception_enabled(target_id, false);
                        }
                        if session.fetch_handle_auth {
                            self.state.set_auth_enabled(target_id, false);
                        }
                        session.resolve_pending_to_continue();
                    }
                }
            }
            TargetEvent::WorkerScriptErrors {
                target_id,
                tab_id: _,
                worker_id: _,
                errors,
                url,
            } => {
                // M120: worker errors go to the worker's own
                // session(s) on this connection (Chrome's shape:
                // `Runtime.exceptionThrown` on the worker
                // session, with the worker script URL as the
                // fallback when the error carries no filename).
                // A page connection has no worker session, so
                // it receives nothing — the BiDi server is the
                // path that surfaces worker errors as the
                // page's `pageerror`.
                let sessions: Vec<String> = self
                    .sessions
                    .iter()
                    .filter(|(_, s)| s.target_id == Some(target_id))
                    .map(|(id, _)| id.clone())
                    .collect();
                for session_id in sessions {
                    out.append(&mut self.exception_event_texts(
                        &SessionKey::Named(session_id),
                        &url,
                        &errors,
                    ));
                }
            }
            TargetEvent::WorkerConsole {
                target_id,
                tab_id: _,
                worker_id: _,
                entries,
            } => {
                // M120: worker console goes to the worker's own
                // session(s), same shape as `WorkerScriptErrors`
                // above.
                let sessions: Vec<String> = self
                    .sessions
                    .iter()
                    .filter(|(_, s)| s.target_id == Some(target_id))
                    .map(|(id, _)| id.clone())
                    .collect();
                for session_id in sessions {
                    out.append(&mut self.console_event_texts(
                        &SessionKey::Named(session_id),
                        &entries,
                    ));
                }
            }
            // M179: child-frame lifecycle. frameAttached /
            // frameNavigated / frameDetached go to Page-enabled
            // sessions on the owning tab; the execution-context
            // events ride along ungated (the attach shape).
            TargetEvent::FrameCreated { info, .. } => {
                let parent_id = if info.parent_frame_id == 0 {
                    ServerState::frame_id(info.tab_id)
                } else {
                    info.parent_frame_id.to_string()
                };
                let mut targets: Vec<(Option<String>, bool)> = self
                    .sessions
                    .iter()
                    .filter(|(_, s)| s.target_id == Some(info.tab_id) && !s.is_worker)
                    .map(|(id, s)| (Some(id.clone()), s.page_enabled))
                    .collect();
                if let Some(session) = &self.default_session {
                    if session.target_id == Some(info.tab_id) && !session.is_worker {
                        targets.push((None, session.page_enabled));
                    }
                }
                for (session_id, page_enabled) in targets {
                    let (context_id, worlds) = {
                        let session = match &session_id {
                            Some(sid) => self.sessions.get_mut(sid),
                            None => self.default_session.as_mut(),
                        };
                        match session {
                            Some(session) => {
                                let id = *session
                                    .frame_contexts
                                    .entry(info.frame_id)
                                    .or_insert_with(|| {
                                        next_context_id()
                                    });
                                // M184: utility worlds created on
                                // the main frame exist in every
                                // child frame too (Chromium
                                // addScriptToEvaluateOnNewDocument
                                // worldName semantics) — without
                                // this context Playwright's
                                // frameLocator locator waits
                                // forever for the child utility
                                // world.
                                let names: Vec<String> = session
                                    .worlds
                                    .iter()
                                    .map(|w| w.name.clone())
                                    .filter(|n| !n.is_empty())
                                    .collect();
                                let worlds: Vec<WorldCtx> = names
                                    .iter()
                                    .map(|name| {
                                        session.frame_world_ctx(info.frame_id, name)
                                    })
                                    .collect();
                                (id, worlds)
                            }
                            None => continue,
                        }
                    };
                    if page_enabled {
                        let params = json!({
                            "frameId": info.frame_id.to_string(),
                            "parentFrameId": parent_id,
                        });
                        let event = match &session_id {
                            Some(sid) => {
                                CdpEvent::for_session("Page.frameAttached", sid, params)
                            }
                            None => CdpEvent::new("Page.frameAttached", params),
                        };
                        out.push(event.to_text());
                    }
                    let params = json!({
                        "context": {
                            "id": context_id,
                            "origin": origin_of(&info.url),
                            "name": "",
                            "auxData": {
                                "isDefault": true,
                                "type": "default",
                                "frameId": info.frame_id.to_string(),
                            },
                        },
                    });
                    let event = match &session_id {
                        Some(sid) => CdpEvent::for_session(
                            "Runtime.executionContextCreated",
                            sid,
                            params,
                        ),
                        None => CdpEvent::new("Runtime.executionContextCreated", params),
                    };
                    out.push(event.to_text());
                    // M184/M204 H13: isolated utility contexts
                    // for the child frame, each its own realm
                    // and context id.
                    for world in &worlds {
                        let params = json!({
                            "context": {
                                "id": world.context_id,
                                "origin": origin_of(&info.url),
                                "name": world.name,
                                "auxData": {
                                    "isDefault": false,
                                    "type": "isolated",
                                    "frameId": info.frame_id.to_string(),
                                },
                            },
                        });
                        let event = match &session_id {
                            Some(sid) => CdpEvent::for_session(
                                "Runtime.executionContextCreated",
                                sid,
                                params,
                            ),
                            None => {
                                CdpEvent::new("Runtime.executionContextCreated", params)
                            }
                        };
                        out.push(event.to_text());
                    }
                }
            }
            TargetEvent::FrameNavigated { info, initial } => {
                let parent_id = if info.parent_frame_id == 0 {
                    ServerState::frame_id(info.tab_id)
                } else {
                    info.parent_frame_id.to_string()
                };
                let loader_id = self.state.loader_id_for(info.tab_id);
                let mut targets: Vec<(Option<String>, bool)> = self
                    .sessions
                    .iter()
                    .filter(|(_, s)| s.target_id == Some(info.tab_id) && !s.is_worker)
                    .map(|(id, s)| (Some(id.clone()), s.page_enabled))
                    .collect();
                if let Some(session) = &self.default_session {
                    if session.target_id == Some(info.tab_id) && !session.is_worker {
                        targets.push((None, session.page_enabled));
                    }
                }
                for (session_id, page_enabled) in targets {
                    if page_enabled {
                        let params = json!({
                            "frame": {
                                "id": info.frame_id.to_string(),
                                "parentId": parent_id,
                                "loaderId": loader_id,
                                "url": info.url,
                                "name": info.name,
                                "securityOrigin": origin_of(&info.url),
                                "mimeType": "text/html",
                            },
                        });
                        let event = match &session_id {
                            Some(sid) => {
                                CdpEvent::for_session("Page.frameNavigated", sid, params)
                            }
                            None => CdpEvent::new("Page.frameNavigated", params),
                        };
                        out.push(event.to_text());
                    }
                    // Initial load: the contextCreated rode with
                    // FrameCreated — no churn (Chrome emits one
                    // context for the first document).
                    if initial {
                        continue;
                    }
                    // Fresh context for the new document: destroy
                    // the old (when this session knew one), mint
                    // + create the new, replay utility worlds.
                    let (old_context, new_context, worlds) = {
                        let session = match &session_id {
                            Some(sid) => self.sessions.get_mut(sid),
                            None => self.default_session.as_mut(),
                        };
                        match session {
                            Some(session) => {
                                let old = session.frame_contexts.get(&info.frame_id).copied();
                                let new_id =
                                    next_context_id();
                                session.frame_contexts.insert(info.frame_id, new_id);
                                let names: Vec<String> = session
                                    .worlds
                                    .iter()
                                    .map(|w| w.name.clone())
                                    .filter(|n| !n.is_empty())
                                    .collect();
                                for name in &names {
                                    session.frame_world_ctx(info.frame_id, name);
                                }
                                let worlds = session
                                    .frame_worlds
                                    .get(&info.frame_id)
                                    .cloned()
                                    .unwrap_or_default();
                                (old, new_id, worlds)
                            }
                            None => continue,
                        }
                    };
                    let mut destroyed_ids: Vec<u32> = old_context.into_iter().collect();
                    destroyed_ids.extend(worlds.iter().map(|w| w.context_id));
                    for old_id in destroyed_ids {
                        let params = json!({ "executionContextId": old_id });
                        let event = match &session_id {
                            Some(sid) => CdpEvent::for_session(
                                "Runtime.executionContextDestroyed",
                                sid,
                                params,
                            ),
                            None => CdpEvent::new(
                                "Runtime.executionContextDestroyed",
                                params,
                            ),
                        };
                        out.push(event.to_text());
                    }
                    for (id, name, is_default, world_type) in
                        std::iter::once((new_context, "", true, "default")).chain(
                            worlds
                                .iter()
                                .map(|w| (w.context_id, w.name.as_str(), false, "isolated")),
                        )
                    {
                        let params = json!({
                            "context": {
                                "id": id,
                                "origin": origin_of(&info.url),
                                "name": name,
                                "auxData": {
                                    "isDefault": is_default,
                                    "type": world_type,
                                    "frameId": info.frame_id.to_string(),
                                },
                            },
                        });
                        let event = match &session_id {
                            Some(sid) => CdpEvent::for_session(
                                "Runtime.executionContextCreated",
                                sid,
                                params,
                            ),
                            None => {
                                CdpEvent::new("Runtime.executionContextCreated", params)
                            }
                        };
                        out.push(event.to_text());
                    }
                }
            }
            TargetEvent::FrameDestroyed { frame_id, tab_id } => {
                let mut targets: Vec<(Option<String>, bool)> = self
                    .sessions
                    .iter()
                    .filter(|(_, s)| s.target_id == Some(tab_id) && !s.is_worker)
                    .map(|(id, s)| (Some(id.clone()), s.page_enabled))
                    .collect();
                if let Some(session) = &self.default_session {
                    if session.target_id == Some(tab_id) && !session.is_worker {
                        targets.push((None, session.page_enabled));
                    }
                }
                for (session_id, page_enabled) in targets {
                    let old_contexts: Vec<u32> = {
                        let session = match &session_id {
                            Some(sid) => self.sessions.get_mut(sid),
                            None => self.default_session.as_mut(),
                        };
                        match session {
                            Some(session) => {
                                let mut ids: Vec<u32> = session
                                    .frame_worlds
                                    .remove(&frame_id)
                                    .unwrap_or_default()
                                    .iter()
                                    .map(|w| w.context_id)
                                    .collect();
                                if let Some(id) = session.frame_contexts.remove(&frame_id) {
                                    ids.insert(0, id);
                                }
                                ids
                            }
                            None => vec![],
                        }
                    };
                    if page_enabled {
                        let params = json!({ "frameId": frame_id.to_string() });
                        let event = match &session_id {
                            Some(sid) => {
                                CdpEvent::for_session("Page.frameDetached", sid, params)
                            }
                            None => CdpEvent::new("Page.frameDetached", params),
                        };
                        out.push(event.to_text());
                    }
                    for old_context in old_contexts {
                        let params = json!({ "executionContextId": old_context });
                        let event = match &session_id {
                            Some(sid) => CdpEvent::for_session(
                                "Runtime.executionContextDestroyed",
                                sid,
                                params,
                            ),
                            None => CdpEvent::new(
                                "Runtime.executionContextDestroyed",
                                params,
                            ),
                        };
                        out.push(event.to_text());
                    }
                }
            }
            TargetEvent::FrameScriptErrors {
                frame_id,
                tab_id,
                errors,
                url,
            } => {
                let mut targets: Vec<Option<String>> = self
                    .sessions
                    .iter()
                    .filter(|(_, s)| s.target_id == Some(tab_id) && !s.is_worker)
                    .map(|(id, _)| Some(id.clone()))
                    .collect();
                if let Some(session) = &self.default_session {
                    if session.target_id == Some(tab_id) && !session.is_worker {
                        targets.push(None);
                    }
                }
                for session_id in targets {
                    for err in &errors {
                        let params = json!({
                            "exceptionDetails": js_error_to_exception_details(
                                err,
                                Some(exception_url(err, &url)),
                            ),
                            "timestamp": self.state.epoch_now(),
                        });
                        let event = match &session_id {
                            Some(sid) => CdpEvent::for_session(
                                "Runtime.exceptionThrown",
                                sid,
                                params,
                            ),
                            None => CdpEvent::new("Runtime.exceptionThrown", params),
                        };
                        out.push(event.to_text());
                    }
                    let _ = frame_id;
                }
            }
            TargetEvent::FrameConsole {
                frame_id,
                tab_id,
                entries,
            } => {
                let mut targets: Vec<(Option<String>, u32, bool)> = self
                    .sessions
                    .iter()
                    .filter(|(_, s)| s.target_id == Some(tab_id) && !s.is_worker)
                    .map(|(id, s)| {
                        (
                            Some(id.clone()),
                            s.frame_contexts.get(&frame_id).copied().unwrap_or(0),
                            s.log_enabled,
                        )
                    })
                    .collect();
                if let Some(session) = &self.default_session {
                    if session.target_id == Some(tab_id) && !session.is_worker {
                        targets.push((
                            None,
                            session.frame_contexts.get(&frame_id).copied().unwrap_or(0),
                            session.log_enabled,
                        ));
                    }
                }
                for (session_id, context_id, log_enabled) in targets {
                    for entry in &entries {
                        let params = json!({
                            "type": console_level_to_cdp(entry.level),
                            "args": [{ "type": "string", "value": entry.message }],
                            "executionContextId": context_id,
                            "timestamp": self.state.epoch_now(),
                        });
                        let event = match &session_id {
                            Some(sid) => CdpEvent::for_session(
                                "Runtime.consoleAPICalled",
                                sid,
                                params,
                            ),
                            None => CdpEvent::new("Runtime.consoleAPICalled", params),
                        };
                        out.push(event.to_text());
                    }
                    if log_enabled {
                        let key = match &session_id {
                            Some(id) => SessionKey::Named(id.clone()),
                            None => SessionKey::Default,
                        };
                        out.extend(self.log_entry_texts(&key, &entries));
                    }
                }
            }
            TargetEvent::InfoChanged { target } => {
                if self.discover {
                    out.push(
                        CdpEvent::new(
                            "Target.targetInfoChanged",
                            json!({ "targetInfo": target }),
                        )
                        .to_text(),
                    );
                }
            }
            TargetEvent::ContextsRecreated { target_id, url, .. } => {
                // A navigation replaced the document: the old
                // execution contexts are gone, new ones exist
                // (same ids, new content). Every session on the
                // target gets `executionContextDestroyed` for the
                // old context, then `executionContextCreated`
                // for the new main world and for each isolated
                // world it created — Playwright replaces its
                // world contexts on navigation and waits for
                // these before any `evaluate`.
                for (session_id, session) in self.sessions.iter() {
                    if session.target_id == Some(target_id) {
                        out.extend(Self::context_recreated_texts(
                            Some(session_id),
                            session,
                            target_id,
                            &url,
                        ));
                    }
                }
                if let Some(session) = &self.default_session {
                    if session.target_id == Some(target_id) {
                        out.extend(Self::context_recreated_texts(
                            None, session, target_id, &url,
                        ));
                    }
                }
            }
            TargetEvent::NavigationStarted {
                target_id,
                loader_id,
                ..
            } => {
                // M44, live: a navigation started. CDP
                // `Page.lifecycleEvent` `"init"` — only to
                // sessions with lifecycle events enabled (and
                // Page enabled, like the `LoadFired` arm). The
                // URL is the REQUESTED one (pre-redirect);
                // `lifecycleEvent` carries no URL.
                let timestamp = self.state.epoch_now();
                let frame_id = ServerState::frame_id(target_id);
                for (session_id, session) in self.sessions.iter() {
                    if session.target_id == Some(target_id)
                        && session.page_enabled
                        && session.lifecycle_enabled
                    {
                        out.push(
                            CdpEvent::for_session(
                                "Page.lifecycleEvent",
                                session_id,
                                json!({
                                    "frameId": frame_id,
                                    "loaderId": loader_id,
                                    "name": "init",
                                    "timestamp": timestamp,
                                }),
                            )
                            .to_text(),
                        );
                    }
                }
                if let Some(session) = &self.default_session {
                    if session.target_id == Some(target_id)
                        && session.page_enabled
                        && session.lifecycle_enabled
                    {
                        out.push(
                            CdpEvent::new(
                                "Page.lifecycleEvent",
                                json!({
                                    "frameId": frame_id,
                                    "loaderId": loader_id,
                                    "name": "init",
                                    "timestamp": timestamp,
                                }),
                            )
                            .to_text(),
                        );
                    }
                }
            }
            // M245: BiDi-only events; CDP stays frozen (M21).
            TargetEvent::UserPromptOpened { .. }
            | TargetEvent::UserPromptClosed { .. }
            | TargetEvent::ScriptMessage { .. }
            | TargetEvent::DownloadWillBegin { .. }
            | TargetEvent::DownloadEnd { .. }
            | TargetEvent::NavigationFailed { .. }
            | TargetEvent::NavigationAborted { .. } => {}
            TargetEvent::NavigationCommitted { .. } => {
                // M98: CDP has no `navigationCommitted` event —
                // the commit is `Page.frameNavigated`, emitted
                // from the `DomContentLoaded` arm below. Empty
                // arm only: `event_texts` matches all
                // `TargetEvent` variants with no catch-all.
            }
            TargetEvent::DomContentLoaded {
                target_id,
                url,
                loader_id,
                ..
            } => {
                // M44, live: early DCL. Emits THREE events, in
                // this order — the order is load-bearing:
                //   1. `Page.frameNavigated` — the COMMIT. It
                //      MUST precede the DCL lifecycle event:
                //      Playwright's `frameCommittedNewDocument-
                //      Navigation` calls `_onClearLifecycle()`,
                //      which WIPES `_firedLifecycleEvents` — a
                //      DCL that arrives before the commit is
                //      recorded and then discarded, and
                //      `goto(waitUntil: 'domcontentloaded')`
                //      times out waiting for an event that will
                //      never come again (proven by the failing
                //      `playwright-early-dcl.mjs` run before
                //      this move + the driver audit in
                //      LOAD_LATENCY_EVALUATION.md §9). The URL
                //      here is the FINAL one (DCL fires after
                //      redirects resolve), so the M39 redirect
                //      gate / `page.url()` are unaffected.
                //   2. `Page.lifecycleEvent` `"DOMContentLoaded"`
                //      (lifecycle-enabled sessions).
                //   3. `Page.domContentEventFired` (Page-enabled
                //      sessions — no lifecycle flag needed, like
                //      `loadEventFired`).
                // `frameNavigated` no longer comes from the
                // `LoadFired` burst (it must not arrive twice).
                let timestamp = self.state.epoch_now();
                let frame_id = ServerState::frame_id(target_id);
                for (session_id, session) in self.sessions.iter() {
                    if session.target_id == Some(target_id) && session.page_enabled {
                        out.push(
                            CdpEvent::for_session(
                                "Page.frameNavigated",
                                session_id,
                                json!({
                                    "frame": {
                                        "id": frame_id,
                                        "loaderId": loader_id,
                                        "url": url,
                                        "securityOrigin": origin_of(&url),
                                        "mimeType": "text/html",
                                    },
                                }),
                            )
                            .to_text(),
                        );
                        if session.lifecycle_enabled {
                            out.push(
                                CdpEvent::for_session(
                                    "Page.lifecycleEvent",
                                    session_id,
                                    json!({
                                        "frameId": frame_id,
                                        "loaderId": loader_id,
                                        "name": "DOMContentLoaded",
                                        "timestamp": timestamp,
                                    }),
                                )
                                .to_text(),
                            );
                        }
                        out.push(
                            CdpEvent::for_session(
                                "Page.domContentEventFired",
                                session_id,
                                json!({ "timestamp": timestamp }),
                            )
                            .to_text(),
                        );
                    }
                }
                if let Some(session) = &self.default_session {
                    if session.target_id == Some(target_id) && session.page_enabled {
                        out.push(
                            CdpEvent::new(
                                "Page.frameNavigated",
                                json!({
                                    "frame": {
                                        "id": frame_id,
                                        "loaderId": loader_id,
                                        "url": url,
                                        "securityOrigin": origin_of(&url),
                                        "mimeType": "text/html",
                                    },
                                }),
                            )
                            .to_text(),
                        );
                        if session.lifecycle_enabled {
                            out.push(
                                CdpEvent::new(
                                    "Page.lifecycleEvent",
                                    json!({
                                        "frameId": frame_id,
                                        "loaderId": loader_id,
                                        "name": "DOMContentLoaded",
                                        "timestamp": timestamp,
                                    }),
                                )
                                .to_text(),
                            );
                        }
                        out.push(
                            CdpEvent::new(
                                "Page.domContentEventFired",
                                json!({ "timestamp": timestamp }),
                            )
                            .to_text(),
                        );
                    }
                }
            }
            TargetEvent::NavigatedWithinDocument { target_id, url, .. } => {
                // M57: same-document URL change
                // (`history.pushState` / `replaceState`). Chrome's
                // `Page.navigatedWithinDocument`
                // (`navigationType: "historyApi"`); Playwright maps
                // it to `frameCommittedSameDocumentNavigation` and
                // updates `frame._url` from it. Plain Page event
                // (no lifecycle flag), like `frameNavigated`.
                let frame_id = ServerState::frame_id(target_id);
                for (session_id, session) in self.sessions.iter() {
                    if session.target_id == Some(target_id) && session.page_enabled {
                        out.push(
                            CdpEvent::for_session(
                                "Page.navigatedWithinDocument",
                                session_id,
                                json!({
                                    "frameId": frame_id,
                                    "url": url,
                                    "navigationType": "historyApi",
                                }),
                            )
                            .to_text(),
                        );
                    }
                }
                if let Some(session) = &self.default_session {
                    if session.target_id == Some(target_id) && session.page_enabled {
                        out.push(
                            CdpEvent::new(
                                "Page.navigatedWithinDocument",
                                json!({
                                    "frameId": frame_id,
                                    "url": url,
                                    "navigationType": "historyApi",
                                }),
                            )
                            .to_text(),
                        );
                    }
                }
            }
            TargetEvent::LoadFired {
                target_id,
                loader_id,
                ..
            } => {
                let timestamp = self.state.epoch_now();
                let frame_id = ServerState::frame_id(target_id);
                // A new document: every session on this target
                // forgets the AX nodes it recorded (M163 D3 —
                // the registry is cleared on load, so a new
                // document re-mints backend ids from 1 and
                // yesterday's entries would collide with
                // today's nodes). The `loadComplete` emission
                // below is the signal for the new document.
                for session in self.sessions.values_mut() {
                    if session.target_id == Some(target_id) {
                        session.ax_requested.clear();
                    }
                }
                if let Some(session) = &mut self.default_session {
                    if session.target_id == Some(target_id) {
                        session.ax_requested.clear();
                    }
                }
                // The lifecycle `load` event ONLY (M44: `init`
                // + `DOMContentLoaded` now fire EARLY, live, via
                // `NavigationStarted` / `DomContentLoaded` —
                // re-emitting them here would double them), then
                // `loadEventFired`. `Page.frameNavigated` is NOT
                // here anymore either: it fires live with the
                // early DCL (see the `DomContentLoaded` arm —
                // the commit MUST precede the DCL event or
                // Playwright wipes it from `_firedLifecycle-
                // Events`). (The `Page.navigate` response was
                // already sent before these events reach the
                // client — see the `LoadFired` comment in
                // actor.rs.)
                // `loadEventFired` goes to sessions with Page
                // enabled; `lifecycleEvent` additionally requires
                // `Page.setLifecycleEventsEnabled(true)`.
                for (session_id, session) in self.sessions.iter() {
                    if session.target_id == Some(target_id) && session.page_enabled {
                        if session.lifecycle_enabled {
                            for name in ["load"] {
                                out.push(
                                    CdpEvent::for_session(
                                        "Page.lifecycleEvent",
                                        session_id,
                                        json!({
                                            "frameId": frame_id,
                                            "loaderId": loader_id,
                                            "name": name,
                                            "timestamp": timestamp,
                                        }),
                                    )
                                    .to_text(),
                                );
                            }
                        }
                        out.push(
                            CdpEvent::for_session(
                                "Page.loadEventFired",
                                session_id,
                                json!({ "timestamp": timestamp }),
                            )
                            .to_text(),
                        );
                    }
                }
                if let Some(session) = &self.default_session {
                    if session.target_id == Some(target_id) && session.page_enabled {
                        if session.lifecycle_enabled {
                            for name in ["load"] {
                                out.push(
                                    CdpEvent::new(
                                        "Page.lifecycleEvent",
                                        json!({
                                            "frameId": frame_id,
                                            "loaderId": loader_id,
                                            "name": name,
                                            "timestamp": timestamp,
                                        }),
                                    )
                                    .to_text(),
                                );
                            }
                        }
                        out.push(
                            CdpEvent::new(
                                "Page.loadEventFired",
                                json!({ "timestamp": timestamp }),
                            )
                            .to_text(),
                        );
                    }
                }
                // M163 revised: `Accessibility.loadComplete`
                // is NOT emitted here — this arm is sync and
                // cannot fetch the root, and the first M163
                // build (root carried in `LoadFired`, built on
                // the engine thread in the navigate tail) split
                // `loadEventFired` out of the response batch
                // and broke Playwright's post-goto `evaluate`
                // (see `ax_root` removal in actor.rs). Record
                // the target; the `ax_load_complete` post-step
                // drains it and emits `loadComplete` with the
                // root fetched from the actor, after the
                // reply is determined. No `ax_enabled` session
                // on the target: the drain drops the flag with
                // no actor call, so non-AX clients pay nothing.
                self.pending_ax_load.insert(target_id);
            }
            TargetEvent::FetchPaused {
                target_id,
                interception_id,
                url,
                method,
                headers,
                resource_type,
                network_request_id,
                decision_tx,
                ..
            } => {
                // M50: only to sessions on this target whose
                // Fetch patterns match the URL (no patterns =
                // pause everything). Each receiving session
                // records the hook's answer channel in its
                // pending table under the interception id — the
                // first decision sent wins. A pause with no
                // receiving session cannot happen (the hook is
                // installed only while the actor's refcount set
                // holds the target, and the refcount is > 0
                // exactly while a session has Fetch enabled) —
                // but if it did, the engine thread would block
                // forever; the fail-open on detach / destroy /
                // disable / disconnect is the backstop, and a
                // session that enables Fetch mid-navigation only
                // arms the NEXT navigation.
                let frame_id = ServerState::frame_id(target_id);
                let header_map: serde_json::Map<String, Value> = headers
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                    .collect();
                let params = json!({
                    "requestId": interception_id,
                    "request": {
                        "url": url,
                        "method": method,
                        "headers": header_map,
                    },
                    "frameId": frame_id,
                    "resourceType": resource_type,
                    "networkId": network_request_id,
                });
                let matching: Vec<String> = self
                    .sessions
                    .iter()
                    .filter(|(_, s)| s.target_id == Some(target_id) && s.fetch_matches(&url))
                    .map(|(id, _)| id.clone())
                    .collect();
                for session_id in matching {
                    if let Some(session) = self.sessions.get_mut(&session_id) {
                        session
                            .pending_interceptions
                            .insert(interception_id.clone(), decision_tx.clone());
                    }
                    out.push(
                        CdpEvent::for_session(
                            "Fetch.requestPaused",
                            &session_id,
                            params.clone(),
                        )
                        .to_text(),
                    );
                }
                if let Some(session) = &mut self.default_session {
                    if session.target_id == Some(target_id) && session.fetch_matches(&url) {
                        session
                            .pending_interceptions
                            .insert(interception_id.clone(), decision_tx.clone());
                        out.push(
                            CdpEvent::new("Fetch.requestPaused", params.clone()).to_text(),
                        );
                    }
                }
            }
            TargetEvent::ResponsePaused {
                target_id,
                url,
                decision_tx,
                ..
            } => {
                // M61: CDP has no response-stage Fetch support —
                // the response pause is BiDi-only. M165 A1:
                // auto-continue ONLY when no BiDi response-phase
                // matcher matches this pause — otherwise wait for
                // the BiDi side's answer instead of pre-empting
                // it (the CDP `cont()` fires synchronously in
                // this event loop, the BiDi answer needs a
                // network round-trip: a deterministic loss
                // before M165). CDP never registers a response
                // matcher, so `would_emit_pause` here consults
                // BiDi matchers only. (The hook is installed
                // only while a session has Fetch enabled OR a
                // BiDi session armed an intercept — this arm
                // must exist even in a CDP-only process, because
                // the actor consults the hook whenever it is
                // installed.)
                if !self.state.actor.would_emit_pause(
                    target_id,
                    InterceptPhase::Response,
                    &url,
                ) {
                    let _ = decision_tx.send(InterceptDecision::cont());
                }
            }
            TargetEvent::AuthPaused {
                target_id,
                interception_id,
                url,
                method,
                resource_type,
                network_request_id: _network_request_id,
                status: _status,
                headers,
                challenges,
                from_cache: _from_cache,
                version: _version,
                redirect_count: _redirect_count,
                body_len: _body_len,
                decision_tx,
                ..
            } => {
                // M146: CDP auth stage. Only to sessions on this
                // target with `fetch_handle_auth` set — the flag
                // ONLY (auth delivery is NOT pattern-filtered:
                // Chrome's `handleAuthRequests` is orthogonal to
                // `patterns`). Each receiving session records the
                // hook's answer channel in its pending table
                // under the interception id — the first decision
                // sent wins. No receiving session → auto-continue
                // (the pre-M146 behavior, preserved exactly).
                // `requestId` is the auth consult's interception
                // id — the same convention as
                // `Fetch.requestPaused.requestId` (plan §2.3: both
                // drivers echo the id back without
                // cross-referencing it). The event has NO
                // `response` field — the live protocol text has
                // none (corrected from the plan's first draft,
                // which listed one); `frameId` / `resourceType`
                // are the live fields. The 401-ness is by
                // construction: the engine consults only on a
                // 401 carrying `WWW-Authenticate`.
                //
                // M146 fix (check-2 race): the fail-open below
                // consults the GLOBAL auth refcount
                // (`ServerState::is_auth_enabled`), NOT whether
                // this connection has a matching session. The
                // pause is broadcast to every connection; a
                // per-connection fail-open lets a connection
                // WITHOUT the flag auto-continue the pause
                // while the connection WITH the flag is still
                // waiting for its client's answer — the first
                // decision wins, so the real answer is dropped
                // and the engine resumes with the 401. No CDP
                // session anywhere with the flag → auto-continue
                // (the pre-M146 behavior, preserved exactly).
                // A session armed somewhere → this connection
                // does nothing; that session's connection emits
                // and its client answers. If the armed session
                // detaches mid-pause, its detach path drains the
                // pending table to Continue — the backstop.
                let frame_id = ServerState::frame_id(target_id);
                let header_map: serde_json::Map<String, Value> = headers
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                    .collect();
                // First challenge in engine order (the server's
                // header order); BiDi carries all, CDP carries
                // one — Chrome's shape. `source` is always
                // "Server": no proxy support (407 out of scope).
                let (scheme, realm) = challenges
                    .first()
                    .cloned()
                    .unwrap_or_default();
                let origin = veyra_core::parse_url(url.as_str())
                    .map(|u| u.serialize_origin())
                    .unwrap_or_default();
                let params = json!({
                    "requestId": interception_id,
                    "request": {
                        "url": url,
                        "method": method,
                        "headers": header_map,
                    },
                    "frameId": frame_id,
                    "resourceType": resource_type,
                    "authChallenge": {
                        "source": "Server",
                        "origin": origin,
                        "scheme": scheme,
                        "realm": realm,
                    },
                });
                let matching: Vec<String> = self
                    .sessions
                    .iter()
                    .filter(|(_, s)| s.target_id == Some(target_id) && s.fetch_handle_auth)
                    .map(|(id, _)| id.clone())
                    .collect();
                let mut emitted = false;
                for session_id in matching {
                    if let Some(session) = self.sessions.get_mut(&session_id) {
                        session
                            .pending_interceptions
                            .insert(interception_id.clone(), decision_tx.clone());
                    }
                    out.push(
                        CdpEvent::for_session(
                            "Fetch.authRequired",
                            &session_id,
                            params.clone(),
                        )
                        .to_text(),
                    );
                    emitted = true;
                }
                if let Some(session) = &mut self.default_session {
                    if session.target_id == Some(target_id) && session.fetch_handle_auth {
                        session
                            .pending_interceptions
                            .insert(interception_id.clone(), decision_tx.clone());
                        out.push(
                            CdpEvent::new("Fetch.authRequired", params.clone()).to_text(),
                        );
                        emitted = true;
                    }
                }
                // M165 A2: auto-continue ONLY when no CDP session
                // anywhere has the auth flag (M146) AND no BiDi
                // auth-phase matcher matches — otherwise wait for
                // the armed side's answer instead of pre-empting
                // it (the mirror race of A1, in the other
                // direction).
                if !emitted
                    && !self.state.is_auth_enabled(target_id)
                    && !self
                        .state
                        .actor
                        .would_emit_pause(target_id, InterceptPhase::Auth, &url)
                {
                    let _ = decision_tx.send(InterceptDecision::cont());
                }
            }
            TargetEvent::NetworkEvents { target_id, events, .. } => {
                // CDP Network events (M39): only to sessions on
                // this target with `Network` enabled — a session
                // that never enabled Network sees none of them.
                // `frameId` is injected here, from the target id
                // (the engine does not know target ids).
                let frame_id = ServerState::frame_id(target_id);
                for event in &events {
                    let method = event.method();
                    let params = event.to_json(&frame_id);
                    for (session_id, session) in self.sessions.iter() {
                        if session.target_id == Some(target_id) && session.network_enabled {
                            out.push(
                                CdpEvent::for_session(method, session_id, params.clone())
                                    .to_text(),
                            );
                        }
                    }
                    if let Some(session) = &self.default_session {
                        if session.target_id == Some(target_id) && session.network_enabled {
                            out.push(CdpEvent::new(method, params.clone()).to_text());
                        }
                    }
                }
            }
        }
        // M148: Target discovery events are broadcast plain on
        // the connection, so the root session (Playwright's
        // browser object) sees them — but a browser CDP session
        // created via `attachToBrowserTarget` only receives
        // messages carrying its `sessionId` (Playwright routes
        // by sessionId). Emit a tagged copy for each browser
        // session on this connection, IN ADDITION to the plain
        // one (the root's page tracking relies on the plain
        // copy). `attachedToTarget` / `executionContextCreated`
        // are NOT duplicated: they belong to the target's own
        // session, and the root already handles them.
        let browser_sessions: Vec<String> = self
            .sessions
            .iter()
            .filter(|(_, s)| s.target_id.is_none())
            .map(|(id, _)| id.clone())
            .collect();
        if !browser_sessions.is_empty() {
            for text in out.clone() {
                if Self::is_target_discovery_event(&text) {
                    for session_id in &browser_sessions {
                        out.push(Self::with_session_id(&text, session_id));
                    }
                }
            }
        }
        out
    }
}

/// Run one WebSocket connection: read messages and dispatch them,
/// forward broadcast target events, exit on close / error /
/// shutdown. A page connection sends its
/// `Runtime.executionContextCreated` immediately: the context
/// exists from the moment the session is established, and clients
/// may evaluate without waiting for another event.
async fn run_connection(
    ws: WebSocketStream<PrependedStream>,
    state: Arc<ServerState>,
    kind: ConnKind,
) {
    let (mut sink, mut stream) = ws.split();
    let mut conn = Connection::new(state.clone(), kind);
    let mut events_rx = state.actor.events();
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    // The page connection's execution context, sent at once.
    if let Some(session) = &conn.default_session {
        // M225 Low: real origin from the target URL, not "".
        let origin = match session.target_id {
            Some(tid) => match state.actor.get_target(tid).await {
                Some(Some(info)) => origin_of(&info.url),
                _ => String::new(),
            },
            None => String::new(),
        };
        let event = CdpEvent::new(
            "Runtime.executionContextCreated",
            json!({
                "context": {
                    "id": session.context_id,
                    "origin": origin,
                    "name": "",
                    "auxData": {
                        "isDefault": true,
                        "type": "default",
                        "frameId": ServerState::frame_id(session.target_id.unwrap_or(0)),
                    },
                },
            }),
        );
        if sink.send(Message::Text(event.to_text().into())).await.is_err() {
            return;
        }
    }
    loop {
        // A connection accepted in the same poll round as the
        // shutdown signal subscribes AFTER the value was stored,
        // so `changed()` would never fire for it — the loop-top
        // read is the only thing that ends it (same reason the
        // accept loop reads at its top).
        if *shutdown_rx.borrow() {
            break;
        }
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            msg = stream.next() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        let text: String = text.as_str().to_string();
                        if let Some(texts) =
                            conn.handle_message(&text, &mut events_rx, &mut sink, &mut stream)
                                .await
                        {
                            let mut failed = false;
                            for out in texts {
                                if sink.send(Message::Text(out.into())).await.is_err() {
                                    failed = true;
                                    break;
                                }
                            }
                            // M163 fix round 2: arm the trio-flush
                            // deadline once the response is out. The
                            // stash must trail the response by a REAL
                            // time gap (see the flush branch below),
                            // so the deadline anchors to the response
                            // send, not to the stash time — a slow
                            // navigate would otherwise let it expire
                            // mid-wait and the flush would land in
                            // the same burst as the response again.
                            if !failed
                                && !conn.pending_trio.is_empty()
                                && conn.pending_trio_due.is_none()
                            {
                                conn.pending_trio_due = Some(
                                    tokio::time::Instant::now()
                                        + std::time::Duration::from_millis(5),
                                );
                            }
                            if failed || conn.close_after_reply {
                                break;
                            }
                        }
                    }
                    Some(Ok(Message::Binary(_))) => {
                        // CDP is text JSON; binary frames are ignored.
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if sink.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_))) => break,
                    Some(Ok(Message::Frame(_))) => {}
                    Some(Err(_)) | None => break,
                }
            }
            event = events_rx.recv() => {
                match event {
                    Ok(event) => {
                        let mut failed = false;
                        for out in conn.event_texts(event) {
                            if sink.send(Message::Text(out.into())).await.is_err() {
                                failed = true;
                                break;
                            }
                        }
                        if failed {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        // M204 H16: missed events are not
                        // replayed and the stream is desynced —
                        // disconnect in a controlled way (the
                        // client sees the close and can
                        // reconnect) instead of hanging.
                        conn.note_lagged(skipped);
                        break;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            // M224: screencast capture tick (100ms) while any
            // session streams and no frame awaits ack.
            _ = tokio::time::sleep(std::time::Duration::from_millis(100)),
                if conn.screencast_due() => {
                let texts = conn.screencast_tick().await;
                let mut failed = false;
                for out in texts {
                    if sink.send(Message::Text(out.into())).await.is_err() {
                        failed = true;
                        break;
                    }
                }
                if failed {
                    break;
                }
            }
            // M163 fix round 2b: flush the `pending_prompt`
            // stash (`InfoChanged` / `ContextsRecreated`) in
            // the next `select!` iteration with NO delay — a
            // `yield_now` branch, the round-1 delivery path.
            // Playwright replaces its world contexts on
            // navigation and waits for the
            // `executionContextDestroyed` / `Created` pair
            // before any `evaluate`; the 5ms delay that
            // `loadEventFired` needs would break the immediate
            // next command here. A `yield_now` is enough for
            // these: they are consumed by the client's
            // persistent message handler, which runs during the
            // burst — unlike a late-attached `loadEventFired`
            // listener, which only runs after it.
            _ = tokio::task::yield_now(), if !conn.pending_prompt.is_empty() => {
                let texts = std::mem::take(&mut conn.pending_prompt);
                let mut failed = false;
                for out in texts {
                    if sink.send(Message::Text(out.into())).await.is_err() {
                        failed = true;
                        break;
                    }
                }
                if failed {
                    break;
                }
            }
            // M163 fix round 2: flush the final-burst texts a wait
            // stashed in `pending_trio`, but ONLY after a real
            // time gap from the response send (deadline in
            // `pending_trio_due`, armed in the message arm above).
            // Round 1 used `yield_now` here — one executor yield,
            // a task boundary but NOT a packet boundary: on
            // loopback the kernel still coalesces the response
            // and the event into one segment, and the client's
            // socket delivers both in a single `data` event, so
            // the `ws` parser emits them synchronously and a raw
            // client attaching its listener after the navigate
            // promise resolves still misses the event
            // (`cdp-media-query` 4/5 on the round-1 build).
            // `TCP_NODELAY` is already set on every accepted
            // stream (line 506, M91) and does NOT help: it only
            // stops Nagle from merging writes, it cannot stop
            // the client's event loop from reading two already-
            // arrived segments in one turn. Only a real delay
            // guarantees the client's loop runs the response's
            // `data` callback (and the microtasks that attach
            // the listener) before the event's segment arrives.
            // 5ms is ~100x the loopback transmit time and
            // invisible to real clients (lifecycle waits are
            // seconds); the deadline is stored, not recomputed,
            // so other branches firing first cannot reset it.
            // No deadline (stash filled without a response, e.g.
            // shutdown path): flush at once, as round 1 did.
            _ = async {
                match conn.pending_trio_due {
                    Some(due) => tokio::time::sleep_until(due).await,
                    None => {}
                }
            }, if !conn.pending_trio.is_empty() => {
                let texts = std::mem::take(&mut conn.pending_trio);
                conn.pending_trio_due = None;
                let mut failed = false;
                for out in texts {
                    if sink.send(Message::Text(out.into())).await.is_err() {
                        failed = true;
                        break;
                    }
                }
                if failed {
                    break;
                }
            }
        }
    }
    // M50: the connection is gone — resolve every pending pause
    // on it to Continue (fail-open) and drop its Fetch-enable
    // refcounts, so no engine thread is left blocked in a hook
    // waiting for a client that will never answer.
    conn.resolve_all_pending();
    // M201 H14: init scripts die with the connection.
    for owner in conn.all_init_owners() {
        let _ = state.actor.remove_init_scripts_of_session(owner).await;
    }
    // Dropping the sink/stream closes the WebSocket.
}
