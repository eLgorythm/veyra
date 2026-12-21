//! WebSocket client (M82) — one background thread per connection.
//!
//! The engine is synchronous and `!Send`; a blocking `read()` on
//! the engine thread would freeze navigation, timers, and every
//! other tab. So the socket lives on a background thread that owns
//! a single-threaded tokio runtime + the tungstenite stream for the
//! life of the connection (the M46 forked-fetch-thread precedent).
//! Two channels cross the boundary, carrying only owned `String`s
//! and small enums — the engine never touches the socket:
//!
//! * outbound: `tokio::sync::mpsc` (bounded, M220 A200-M7 —
//!   overflow queues in the JS binding and drains on tick, so
//!   `send()` never blocks and never drops). The JS side sends
//!   from synchronous code via `Sender::try_send` (a plain
//!   sync call, no runtime needed); the thread awaits `recv()` in
//!   its async loop. A `std::sync::mpsc` cannot be awaited, so the
//!   outbound direction is tokio's channel — the one deliberate
//!   letter-vs-intent choice against plan §1.3, which says
//!   `std::sync::mpsc` for both. The guarantees are the same:
//!   owned values only, no socket leaves the thread.
//! * inbound: `std::sync::mpsc::sync_channel` (bounded, M220 —
//!   a flooding peer back-pressures into the TCP window instead
//!   of growing memory). The engine polls it with
//!   `try_recv` from `BoaRuntime::tick` (the M32 pump) and never
//!   blocks on it.
//!
//! M220 A200-M7: DNS, TCP connect, TLS and the handshake each
//! carry a timeout (`WS_CONNECT_TIMEOUT`); the handshake sends
//! the context's `Cookie` header when the host provides one.
//!
//! TLS (`wss`) uses the ENGINE's own TLS stack, not
//! tokio-tungstenite's TLS feature: the plan's
//! `rustls-tls-webpki-roots` feature would have pulled
//! `webpki-roots 0.26.11`, whose source is NOT in the local
//! registry cache, so `cargo build --offline` fails on it (the
//! §1.2 contingency — no network fetch was made, nothing was
//! vendored). Instead `wss` wraps the TCP stream in
//! `tokio-rustls` with a `rustls::ClientConfig` built from the
//! same `webpki-roots 1.x` trust roots as navigation
//! (`hyper-rustls` with webpki roots), then handshakes with
//! `client_async` over the already-connected stream. Verification
//! is always on; a self-signed server cert is rejected, exactly
//! like navigation (the storage test proved the refusal is
//! correct behavior, not a bug). There is no flag to disable it.
//!
//! The thread answers pings automatically: tungstenite replies to
//! a `Ping` with a `Pong` inside `read()` — no JS-visible ping
//! API exists, and none is needed.
//!
//! The thread exits quietly (never panics) when the receiver is
//! dropped (page navigated away, runtime dropped): the inbound
//! `send` fails, the loop returns. Likewise when the outbound
//! sender drops, the thread closes the socket and returns — a
//! socket whose page goes away does not leak a thread.

use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc as std_mpsc, Arc,
};

use futures_util::{SinkExt, StreamExt};
use rustls_pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::mpsc as tokio_mpsc;
use tokio_tungstenite::{
    client_async, WebSocketStream,
    tungstenite::{
        client::ClientRequestBuilder,
        handshake::client::Response,
        http::{header::SEC_WEBSOCKET_PROTOCOL, Uri},
        protocol::{frame::coding::CloseCode, CloseFrame, Message},
    },
};
use veyra_core::parse_url;

use crate::client::{address_space_of_host, address_space_of_ip, AddressSpace};

/// One inbound event for the engine. The engine translates each
/// into JS events on the `WebSocket` instance (`open` /
/// `message` / `error` / `close`).
#[derive(Debug)]
pub enum WsInbound {
    /// Handshake completed; `protocol` is the server-selected
    /// subprotocol, or `""` when none was selected.
    Opened { protocol: String },
    /// A text frame. The payload is valid UTF-8 by construction
    /// (tungstenite validates it).
    Text(String),
    /// A binary frame. The engine delivers it as a `Blob` or
    /// `ArrayBuffer` per the instance's `binaryType` (M178 —
    /// M82 dropped these; Blob/ArrayBuffer exist since M83).
    Binary(Vec<u8>),
    /// The connection closed. `was_clean` is true only when a
    /// close frame was exchanged; a bare TCP close is code 1006
    /// with `was_clean: false` (spec).
    Closed {
        code: u16,
        reason: String,
        was_clean: bool,
    },
    /// The connection failed (handshake / transport error). The
    /// engine fires `error` then `close` (code 1006, not clean),
    /// in that order (spec).
    Failed(String),
}

/// One outbound instruction from JS to the thread.
#[derive(Debug)]
pub enum WsOutbound {
    Text(String),
    /// A binary frame (M178): `send(Blob / ArrayBuffer /
    /// ArrayBufferView)` payload bytes.
    Binary(Vec<u8>),
    Close(Option<(u16, String)>),
}

/// Shared `bufferedAmount` counter (M178): the JS binding adds
/// a payload's byte length when it enqueues a send; the thread
/// subtracts it once the frame is written to the socket. What
/// remains is exactly "bytes queued but not yet transmitted"
/// (the spec definition), for text and binary alike.
pub type WsBufferedAmount = Arc<AtomicU64>;

/// The outbound sender type, so callers (e.g. `veyra-js`) never
/// need `tokio` as a direct dependency.
pub type WsOutboundSender = tokio_mpsc::Sender<WsOutbound>;
/// Re-exported so `veyra-js` needs no tokio dependency.
pub type WsTrySendError = tokio_mpsc::error::TrySendError<WsOutbound>;

/// M220 A200-M7: per-phase connect timeout (DNS / TCP / TLS /
/// handshake).
pub const WS_CONNECT_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(10);
/// M220: bounded channel capacities (messages).
pub const WS_CHANNEL_CAPACITY: usize = 256;

/// M202 H10: who is opening this socket, for Private
/// Network Access. `space` is the initiator document's
/// address space (a hostname initiator is assumed public —
/// same rule as HTTP); `host` enables the same-host
/// exemption. `None` at the `spawn_ws` call site means no
/// initiator context (internal/test) and no PNA check.
#[derive(Debug, Clone)]
pub struct WsPnaContext {
    pub space: AddressSpace,
    pub host: String,
}

/// Spawn the background thread for one connection and return
/// `(outbound_sender, inbound_receiver, buffered_amount)`.
///
/// `url` must already be resolved to an absolute `ws:` / `wss:`
/// URL (the binding validates the scheme before calling here).
/// `protocols` are sent as `Sec-WebSocket-Protocol`;
/// `origin` (the document's origin, `scheme://host[:port]`) is
/// sent as the `Origin` header, or omitted when `None`.
/// `pna` is the initiator context for the private-network
/// check (M202): the thread resolves the target host,
/// refuses answers more private than the initiator (DNS
/// rebinding included — there is no PNA preflight path for
/// WebSocket in Veyra, so opt-in does not apply here), and
/// dials a validated address directly (pinning).
/// The thread starts connecting immediately; the handshake result
/// arrives as `WsInbound::Opened` / `WsInbound::Failed`.
pub fn spawn_ws(
    url: &str,
    protocols: &[String],
    origin: Option<&str>,
    pna: Option<WsPnaContext>,
    cookie: Option<String>,
) -> (
    tokio_mpsc::Sender<WsOutbound>,
    std_mpsc::Receiver<WsInbound>,
    WsBufferedAmount,
) {
    let (out_tx, out_rx) = tokio_mpsc::channel::<WsOutbound>(WS_CHANNEL_CAPACITY);
    let (in_tx, in_rx) = std_mpsc::sync_channel::<WsInbound>(WS_CHANNEL_CAPACITY);
    let buffered: WsBufferedAmount = Arc::new(AtomicU64::new(0));
    let buffered_thread = buffered.clone();
    let url = url.to_string();
    let protocols = protocols.to_vec();
    let origin = origin.map(|o| o.to_string());
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(_) => {
                // No runtime, no connection — report the failure
                // instead of panicking the thread.
                let _ = in_tx.send(WsInbound::Failed(
                    "could not build a tokio runtime".to_string(),
                ));
                return;
            }
        };
        rt.block_on(run_ws(
            url,
            protocols,
            origin,
            pna,
            cookie,
            out_rx,
            in_tx,
            buffered_thread,
        ));
    });
    (out_tx, in_rx, buffered)
}

/// Build the handshake request: the URL plus the `Origin` and
/// `Sec-WebSocket-Protocol` headers. `ClientRequestBuilder`
/// starts from the `Uri` — which generates the required upgrade
/// headers (`Host`, `Connection`, `Upgrade`,
/// `Sec-WebSocket-Version`, `Sec-WebSocket-Key`) — and appends
/// the custom headers. (Building an `http::Request` by hand
/// does NOT add the key: `IntoClientRequest for Request`
/// returns it as-is, and the handshake then fails with
/// "Missing, duplicated or incorrect header sec-websocket-key".)
fn build_request(
    url: &str,
    protocols: &[String],
    origin: Option<&str>,
    cookie: Option<&str>,
) -> Result<ClientRequestBuilder, String> {
    let uri: Uri = url
        .parse()
        .map_err(|e| format!("bad WebSocket request: bad URL: {e}"))?;
    let mut builder = ClientRequestBuilder::new(uri);
    if let Some(origin) = origin {
        builder = builder.with_header("Origin", origin);
    }
    // M220 A200-M7: cookies ride the handshake like a browser.
    if let Some(cookie) = cookie {
        builder = builder.with_header("Cookie", cookie);
    }
    for protocol in protocols {
        builder = builder.with_sub_protocol(protocol);
    }
    Ok(builder)
}

/// The engine's own TLS connector for `wss`: `rustls` with the
/// same webpki-roots 1.x trust roots as navigation. Built per
/// connection (cheap: ~150 roots) so no shared mutable state
/// crosses into the thread.
fn tls_connector() -> tokio_rustls::TlsConnector {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tokio_rustls::TlsConnector::from(Arc::new(config))
}

/// The thread body: parse the URL, connect TCP (wrapping in TLS
/// for `wss`), handshake, then run the frame loop.
async fn run_ws(
    url: String,
    protocols: Vec<String>,
    origin: Option<String>,
    pna: Option<WsPnaContext>,
    cookie: Option<String>,
    out_rx: tokio_mpsc::Receiver<WsOutbound>,
    in_tx: std_mpsc::SyncSender<WsInbound>,
    buffered: WsBufferedAmount,
) {
    let fail = |msg: String| {
        let _ = in_tx.send(WsInbound::Failed(msg));
    };
    let parsed = match parse_url(&url) {
        Ok(u) => u,
        Err(e) => {
            fail(format!("WebSocket connect failed: bad URL: {e:?}"));
            return;
        }
    };
    if parsed.scheme != "ws" && parsed.scheme != "wss" {
        fail(format!(
            "WebSocket connect failed: unsupported scheme '{}'",
            parsed.scheme
        ));
        return;
    }
    let port = match parsed.effective_port() {
        Some(p) => p,
        None => {
            fail("WebSocket connect failed: no port for scheme".to_string());
            return;
        }
    };
    // M202 H10: resolve, validate, pin. The hostname is
    // resolved HERE and the TCP connect dials a validated
    // SocketAddr directly — `TcpStream::connect(hostname)`
    // would re-resolve inside, reopening the rebinding
    // TOCTOU window. With an initiator context, any answer
    // more private than the initiator refuses the whole
    // connection (mixed answers fail closed, as HTTP).
    let host = parsed.host.trim_matches(|c| c == '[' || c == ']').to_string();
    let addrs: Vec<std::net::SocketAddr> =
        match host.parse::<std::net::IpAddr>() {
            Ok(ip) => vec![std::net::SocketAddr::new(ip, port)],
            Err(_) => {
                match tokio::time::timeout(
                    WS_CONNECT_TIMEOUT,
                    tokio::net::lookup_host((host.as_str(), port)),
                )
                .await
                {
                    Ok(Ok(it)) => it.collect(),
                    Ok(Err(e)) => {
                        fail(format!("WebSocket connect failed: {e}"));
                        return;
                    }
                    Err(_) => {
                        fail("WebSocket connect failed: DNS timed out".to_string());
                        return;
                    }
                }
            }
        };
    if addrs.is_empty() {
        fail(format!("WebSocket connect failed: no addresses for {host}"));
        return;
    }
    if let Some(ctx) = &pna {
        let same_host = ctx.host.eq_ignore_ascii_case(&host);
        // A literal-known target space (localhost/.local)
        // counts even if DNS answers something else.
        let literal_space = address_space_of_host(&host);
        let blocked = !same_host
            && (literal_space.is_some_and(|sp| sp > ctx.space)
                || addrs
                    .iter()
                    .any(|a| address_space_of_ip(a.ip()) > ctx.space));
        if blocked {
            fail(
                "WebSocket connect failed: private network access blocked"
                    .to_string(),
            );
            return;
        }
    }
    // Dial the validated addresses in order (happy-eyeballs
    // lite: sequential, first success wins).
    let mut tcp = None;
    let mut last_err = None;
    for addr in &addrs {
        match tokio::time::timeout(WS_CONNECT_TIMEOUT, TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => {
                tcp = Some(stream);
                break;
            }
            Ok(Err(e)) => last_err = Some(e),
            Err(_) => {
                last_err = Some(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "connect timed out",
                ))
            }
        }
    }
    let tcp = match tcp {
        Some(tcp) => tcp,
        None => {
            fail(format!(
                "WebSocket connect failed: {}",
                last_err.map(|e| e.to_string()).unwrap_or_default()
            ));
            return;
        }
    };
    let request = match build_request(&url, &protocols, origin.as_deref(), cookie.as_deref()) {
        Ok(req) => req,
        Err(e) => {
            fail(e);
            return;
        }
    };
    if parsed.scheme == "ws" {
        match tokio::time::timeout(WS_CONNECT_TIMEOUT, client_async(request, tcp)).await {
            Ok(Ok((stream, response))) => {
                run_connected(stream, response, out_rx, in_tx, buffered).await;
            }
            Ok(Err(e)) => fail(format!("WebSocket connect failed: {e}")),
            Err(_) => fail("WebSocket connect failed: handshake timed out".to_string()),
        }
        return;
    }
    // `wss`: TLS first (SNI = the host), then the handshake over
    // the encrypted stream. A bad cert fails here, before any
    // WebSocket bytes are sent — the refusal is the correct
    // behavior, not a bug.
    let server_name = match ServerName::try_from(parsed.host.clone()) {
        Ok(name) => name,
        Err(e) => {
            fail(format!("WebSocket connect failed: bad TLS name: {e}"));
            return;
        }
    };
    let tls = match tokio::time::timeout(
        WS_CONNECT_TIMEOUT,
        tls_connector().connect(server_name, tcp),
    )
    .await
    {
        Ok(Ok(tls)) => tls,
        Ok(Err(e)) => {
            fail(format!("WebSocket connect failed: TLS error: {e}"));
            return;
        }
        Err(_) => {
            fail("WebSocket connect failed: TLS timed out".to_string());
            return;
        }
    };
    match tokio::time::timeout(WS_CONNECT_TIMEOUT, client_async(request, tls)).await {
        Ok(Ok((stream, response))) => {
            run_connected(stream, response, out_rx, in_tx, buffered).await;
        }
        Ok(Err(e)) => fail(format!("WebSocket connect failed: {e}")),
        Err(_) => fail("WebSocket connect failed: handshake timed out".to_string()),
    }
}

/// The frame loop over an established connection: `select` the
/// socket stream against the outbound channel until either side
/// ends.
async fn run_connected<S>(
    stream: WebSocketStream<S>,
    response: Response,
    mut out_rx: tokio_mpsc::Receiver<WsOutbound>,
    in_tx: std_mpsc::SyncSender<WsInbound>,
    buffered: WsBufferedAmount,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let protocol = response
        .headers()
        .get(SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if in_tx.send(WsInbound::Opened { protocol }).is_err() {
        // Receiver dropped before the handshake finished — the
        // page is gone; exit quietly.
        return;
    }
    let (mut sink, mut source) = stream.split();
    loop {
        let next_fut = source.next();
        let recv_fut = out_rx.recv();
        futures_util::pin_mut!(next_fut, recv_fut);
        let msg = futures_util::future::select(next_fut, recv_fut).await;
        match msg {
            futures_util::future::Either::Left((incoming, _)) => match incoming {
                Some(Ok(Message::Text(text))) => {
                    if in_tx
                        .send(WsInbound::Text(text.as_str().to_string()))
                        .is_err()
                    {
                        break;
                    }
                }
                Some(Ok(Message::Binary(bytes))) => {
                    if in_tx
                        .send(WsInbound::Binary(bytes.to_vec()))
                        .is_err()
                    {
                        break;
                    }
                }
                Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => {
                    // Answered / ignored inside tungstenite's
                    // read path; nothing to forward.
                }
                Some(Ok(Message::Close(frame))) => {
                    let (code, reason) = match frame {
                        Some(CloseFrame { code, reason }) => {
                            (u16::from(code), reason.to_string())
                        }
                        None => (1005u16, String::new()),
                    };
                    let _ = in_tx.send(WsInbound::Closed {
                        code,
                        reason,
                        was_clean: true,
                    });
                    // Flush tungstenite's automatic close reply
                    // (queued by `do_close` when the peer's frame
                    // arrived) before dropping the stream — else
                    // the peer sees a bare TCP close.
                    let _ = sink.flush().await;
                    break;
                }
                Some(Ok(Message::Frame(_))) => {
                    // A raw frame never surfaces here (the stream
                    // yields decoded messages only); ignore it
                    // rather than crashing on an unreachable arm.
                }
                Some(Err(e)) => {
                    let _ = in_tx.send(WsInbound::Failed(format!("WebSocket error: {e}")));
                    break;
                }
                None => {
                    // TCP closed without a close frame: abnormal
                    // closure (spec code 1006, not clean).
                    let _ = in_tx.send(WsInbound::Closed {
                        code: 1006,
                        reason: String::new(),
                        was_clean: false,
                    });
                    break;
                }
            },
            futures_util::future::Either::Right((outgoing, _)) => match outgoing {
                Some(WsOutbound::Text(text)) => {
                    let len = text.len() as u64;
                    let failed = sink.send(Message::Text(text.into())).await.is_err();
                    // Written (or the connection is dead either
                    // way): the bytes leave `bufferedAmount`.
                    let _ = buffered.try_update(
                        Ordering::SeqCst,
                        Ordering::SeqCst,
                        |v| Some(v.saturating_sub(len)),
                    );
                    if failed {
                        let _ = in_tx
                            .send(WsInbound::Failed("WebSocket send failed".to_string()));
                        break;
                    }
                }
                Some(WsOutbound::Binary(bytes)) => {
                    let len = bytes.len() as u64;
                    let failed = sink
                        .send(Message::Binary(bytes.into()))
                        .await
                        .is_err();
                    let _ = buffered.try_update(
                        Ordering::SeqCst,
                        Ordering::SeqCst,
                        |v| Some(v.saturating_sub(len)),
                    );
                    if failed {
                        let _ = in_tx
                            .send(WsInbound::Failed("WebSocket send failed".to_string()));
                        break;
                    }
                }
                Some(WsOutbound::Close(close)) => {
                    let frame = close.map(|(code, reason)| CloseFrame {
                        code: CloseCode::from(code),
                        reason: reason.into(),
                    });
                    // A failed close send means the socket is
                    // already dead; report it as a failure rather
                    // than hanging on a peer answer that cannot
                    // come.
                    if sink.send(Message::Close(frame)).await.is_err() {
                        let _ = in_tx
                            .send(WsInbound::Failed("WebSocket close failed".to_string()));
                        break;
                    }
                    // Keep reading: the peer's close frame (or
                    // the TCP close) arrives on the Left arm.
                }
                None => {
                    // All outbound senders dropped (the JS object
                    // was collected / the runtime went away):
                    // close the socket and exit — no leak, no
                    // dangling thread.
                    let _ = sink.close().await;
                    break;
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::accept_async;

    /// A minimal echo server on a loopback port: echoes text and
    /// binary frames; the text `"send-binary"` makes the server
    /// send one binary frame back (so the client can observe the
    /// binary path without a binary-capable sender). When
    /// `select_protocol` is true the server selects `"chat"` as
    /// the subprotocol (via `accept_hdr_async`); otherwise it
    /// selects none — which per RFC 6455 §4.1 FAILS the
    /// handshake when the client offered protocols (tungstenite
    /// enforces this, correctly).
    async fn echo_server() -> u16 {
        echo_server_select(false).await
    }

    async fn echo_server_select(select_protocol: bool) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut ws = if select_protocol {
                        match tokio_tungstenite::accept_hdr_async(
                            stream,
                            |_req: &tokio_tungstenite::tungstenite::http::Request<()>,
                             mut resp: tokio_tungstenite::tungstenite::http::Response<()>| {
                                resp.headers_mut().insert(
                                    SEC_WEBSOCKET_PROTOCOL,
                                    "chat".parse().unwrap(),
                                );
                                Ok(resp)
                            },
                        )
                        .await
                        {
                            Ok(ws) => ws,
                            Err(_) => return,
                        }
                    } else {
                        match accept_async(stream).await {
                            Ok(ws) => ws,
                            Err(_) => return,
                        }
                    };
                    while let Some(msg) = ws.next().await {
                        let msg = match msg {
                            Ok(m) => m,
                            Err(_) => break,
                        };
                        match msg {
                            Message::Text(t) => {
                                if t.as_str() == "send-binary" {
                                    if ws
                                        .send(Message::Binary(b"bin".as_slice().into()))
                                        .await
                                        .is_err()
                                    {
                                        break;
                                    }
                                } else if ws.send(Message::Text(t)).await.is_err() {
                                    break;
                                }
                            }
                            Message::Binary(b) => {
                                if ws.send(Message::Binary(b)).await.is_err() {
                                    break;
                                }
                            }
                            Message::Close(_) => {
                                // tungstenite already queued the
                                // close reply when it read the
                                // peer's close frame (`do_close`);
                                // flush it out. Sending an explicit
                                // close frame here would REPLACE the
                                // queued reply (and fail in
                                // `ClosedByPeer` state), leaving the
                                // peer with a bare TCP close — the
                                // client correctly reports that as
                                // "connection reset without closing
                                // handshake".
                                let _ = futures_util::SinkExt::flush(&mut ws).await;
                                break;
                            }
                            _ => {}
                        }
                    }
                });
            }
        });
        port
    }

    /// Drain the inbound channel until `pred` matches, or fail
    /// after 200 polls. Async (tokio sleep, never
    /// `std::thread::sleep`): a blocking sleep would starve the
    /// single-threaded `#[tokio::test]` runtime the echo server
    /// runs on, and the handshake would never complete.
    async fn recv_until(
        rx: &std_mpsc::Receiver<WsInbound>,
        mut pred: impl FnMut(&WsInbound) -> bool,
    ) -> WsInbound {
        for _ in 0..200 {
            match rx.try_recv() {
                Ok(m) => {
                    if pred(&m) {
                        return m;
                    }
                }
                Err(std_mpsc::TryRecvError::Empty) => {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
                Err(std_mpsc::TryRecvError::Disconnected) => {
                    panic!("inbound channel disconnected before the expected message");
                }
            }
        }
        panic!("timed out waiting for the expected inbound message");
    }

    #[tokio::test]
    async fn echo_round_trip_and_close() {
        let port = echo_server().await;
        let (tx, rx, _buffered) = spawn_ws(&format!("ws://127.0.0.1:{port}/"), &[], None, None, None);
        match recv_until(&rx, |m| matches!(m, WsInbound::Opened { .. })).await {
            WsInbound::Opened { protocol } => assert_eq!(protocol, ""),
            other => panic!("expected Opened, got {other:?}"),
        }
        tx.try_send(WsOutbound::Text("hello-ws".to_string())).unwrap();
        match recv_until(&rx, |m| matches!(m, WsInbound::Text(_))).await {
            WsInbound::Text(t) => assert_eq!(t, "hello-ws"),
            other => panic!("expected Text echo, got {other:?}"),
        }
        tx.try_send(WsOutbound::Close(Some((1000, String::new()))))
            .unwrap();
        match recv_until(&rx, |m| matches!(m, WsInbound::Closed { .. })).await {
            WsInbound::Closed {
                code,
                was_clean, ..
            } => {
                assert_eq!(code, 1000);
                assert!(was_clean);
            }
            other => panic!("expected Closed, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn binary_frame_delivered_with_payload() {
        let port = echo_server().await;
        let (tx, rx, buffered) = spawn_ws(&format!("ws://127.0.0.1:{port}/"), &[], None, None, None);
        recv_until(&rx, |m| matches!(m, WsInbound::Opened { .. })).await;
        tx.try_send(WsOutbound::Text("send-binary".to_string()))
            .unwrap();
        // The server answers with one binary frame `b"bin"`;
        // the payload crosses the channel intact (M178 — M82
        // discarded it at the socket).
        match recv_until(&rx, |m| matches!(m, WsInbound::Binary(_))).await {
            WsInbound::Binary(bytes) => assert_eq!(bytes, b"bin"),
            other => panic!("expected Binary payload, got {other:?}"),
        }
        // Outbound binary echoes back byte-exact, including
        // non-UTF-8 bytes and the empty frame.
        for payload in [vec![0u8, 255, 1, 254], Vec::new()] {
            buffered.fetch_add(payload.len() as u64, Ordering::SeqCst);
            tx.try_send(WsOutbound::Binary(payload.clone())).unwrap();
            match recv_until(&rx, |m| matches!(m, WsInbound::Binary(_))).await {
                WsInbound::Binary(bytes) => assert_eq!(bytes, payload),
                other => panic!("expected Binary echo, got {other:?}"),
            }
            // The frame was written before its echo could
            // arrive, so the counter is back to zero.
            assert_eq!(buffered.load(Ordering::SeqCst), 0);
        }
        // The connection is still usable afterwards.
        tx.try_send(WsOutbound::Text("still-alive".to_string()))
            .unwrap();
        match recv_until(&rx, |m| matches!(m, WsInbound::Text(_))).await {
            WsInbound::Text(t) => assert_eq!(t, "still-alive"),
            other => panic!("expected Text echo, got {other:?}"),
        }
    }

    /// M202 H10: a public initiator may not open a socket
    /// to a loopback target — refused before connect, even
    /// though the server is listening. A loopback initiator
    /// to the same server connects (echo test above).
    #[tokio::test]
    async fn pna_public_initiator_to_loopback_blocked() {
        let port = echo_server().await;
        let (_tx, rx, _buffered) = spawn_ws(
            &format!("ws://127.0.0.1:{port}/"),
            &[],
            Some("https://public.example"),
            Some(WsPnaContext {
                space: AddressSpace::Public,
                host: "public.example".to_string(),
            }),
            None,
        );
        match recv_until(&rx, |m| matches!(m, WsInbound::Failed(_))).await {
            WsInbound::Failed(msg) => {
                assert!(msg.contains("private network"), "{msg}")
            }
            other => panic!("expected Failed, got {other:?}"),
        }
        // Hostname form (localhost resolves to loopback):
        // the rebinding shape, also refused.
        let (_tx, rx, _buffered) = spawn_ws(
            &format!("ws://localhost:{port}/"),
            &[],
            Some("https://public.example"),
            Some(WsPnaContext {
                space: AddressSpace::Public,
                host: "public.example".to_string(),
            }),
            None,
        );
        match recv_until(&rx, |m| matches!(m, WsInbound::Failed(_))).await {
            WsInbound::Failed(msg) => {
                assert!(msg.contains("private network"), "{msg}")
            }
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn handshake_failure_reports_failed() {
        // Nothing listens on this port.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let (_tx, rx, _buffered) = spawn_ws(&format!("ws://127.0.0.1:{port}/"), &[], None, None, None);
        match recv_until(&rx, |m| matches!(m, WsInbound::Failed(_))).await {
            WsInbound::Failed(_) => {}
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn protocol_negotiation() {
        let port = echo_server_select(true).await;
        let (tx, rx, _buffered) = spawn_ws(
            &format!("ws://127.0.0.1:{port}/"),
            &["chat".to_string(), "superchat".to_string()],
            Some("http://127.0.0.1"),
            None,
            None,
        );
        // The server selects "chat" (the first offered protocol
        // it supports); the client reports the selection. (A
        // server that selects NONE when protocols were offered
        // fails the handshake per RFC 6455 §4.1 — tungstenite
        // enforces it, correctly — so the plain echo server
        // cannot serve this test.)
        match recv_until(&rx, |m| matches!(m, WsInbound::Opened { .. })).await {
            WsInbound::Opened { protocol } => assert_eq!(protocol, "chat"),
            other => panic!("expected Opened, got {other:?}"),
        }
        drop(tx);
        // Dropping the outbound sender must not hang the thread:
        // the run loop exits on channel disconnect.
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
