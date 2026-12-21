//! Combined CDP+BiDi server (M122): one process, one engine,
//! two listeners.
//!
//! `veyra devtools` (:9222) and `veyra bidi` (:9223) each start
//! their OWN `EngineActor` — two engines, two tab sets,
//! invisible to each other. This handle starts ONE engine (on
//! the CDP side, via `DevToolsServer::start_shared`) and hands
//! its actor and shutdown channel to the BiDi server
//! (`BidiServer::start_with_actor`) instead of starting a
//! second engine. (The broadcast channel needs no handing
//! over: the actor carries its Sender, and both servers
//! subscribe through it.) A tab created over BiDi appears in
//! CDP `/json/list`; a tab created over CDP appears in BiDi
//! `browsingContext.getTree`.
//!
//! Why the handle lives here: the two server crates do NOT
//! depend on each other, and the CLI crate (`veyra-cli`)
//! depends on both — this is the only crate that can see both
//! constructors. No new crate: the handle is ~150 lines and
//! owns no protocol logic of its own.
//!
//! Sharp edges, all in one place:
//! - The actor carries the CDP browser URL
//!   (`browser_ws_url` has exactly one consumer,
//!   `/json/version`'s `webSocketDebuggerUrl` — a BiDi root
//!   URL there would be wrong). `start_shared` builds it.
//! - ONE shutdown Sender is shared by both `ServerState`s, so
//!   a close from EITHER side (`Browser.close` /
//!   `browser.close`) — or `shutdown()` here, or Ctrl-C in
//!   either serve loop — stops BOTH listeners.
//! - The engine `JoinHandle` is joined EXACTLY once, here:
//!   neither serve loop owns it in combined mode. The handle
//!   holds NO actor clone of its own — the two states hold the
//!   only clones, so the engine thread exits when both servers
//!   have drained and dropped their states, and only then does
//!   the join return.
//! - The two `NEXT_SERVER_ID` counters stay per-crate (the
//!   single-protocol paths are untouched); the combined
//!   browser id is minted once, on the CDP side.

use std::net::SocketAddr;
use std::thread::JoinHandle;

use veyra_bidi::BidiServer;
use veyra_devtools::DevToolsServer;

/// Starting the combined server fails when either side fails
/// to bind (the other side is already shut down again by then:
/// `start_shared`'s server drops cleanly if the BiDi bind
/// fails — its `Drop` shuts the listener down; the detached
/// engine thread exits on its own once the CDP state's actor
/// clone drops).
#[derive(Debug)]
pub enum CombinedError {
    Cdp(veyra_devtools::ServerError),
    Bidi(veyra_bidi::ServerError),
}

impl std::fmt::Display for CombinedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CombinedError::Cdp(e) => write!(f, "veyra both (CDP): {e}"),
            CombinedError::Bidi(e) => write!(f, "veyra both (BiDi): {e}"),
        }
    }
}

impl std::error::Error for CombinedError {}

impl From<veyra_devtools::ServerError> for CombinedError {
    fn from(e: veyra_devtools::ServerError) -> Self {
        CombinedError::Cdp(e)
    }
}

impl From<veyra_bidi::ServerError> for CombinedError {
    fn from(e: veyra_bidi::ServerError) -> Self {
        CombinedError::Bidi(e)
    }
}

/// A running combined server. Owns both listeners; dropping it
/// (or `shutdown()`) stops both, drops the engine, and joins
/// all three threads (two server threads + the one engine
/// thread).
pub struct CombinedServer {
    cdp: DevToolsServer,
    bidi: BidiServer,
    engine_thread: Option<JoinHandle<()>>,
}

impl CombinedServer {
    /// Bind `127.0.0.1:{cdp_port}` (CDP) and
    /// `127.0.0.1:{bidi_port}` (BiDi) (`0` picks an ephemeral
    /// port on either side), start ONE engine thread, and
    /// return. The engine starts with ONE blank page
    /// (`about:blank`, tab 1) — one tab, not two.
    pub fn start(cdp_port: u16, bidi_port: u16) -> Result<Self, CombinedError> {
        let shared = DevToolsServer::start_shared(cdp_port)?;
        let bidi = BidiServer::start_with_actor(bidi_port, shared.actor, shared.shutdown_tx)?;
        Ok(Self {
            cdp: shared.server,
            bidi,
            engine_thread: Some(shared.engine_thread),
        })
    }

    pub fn cdp_local_addr(&self) -> SocketAddr {
        self.cdp.local_addr()
    }

    /// The BiDi listener's bound socket address. The
    /// loopback-only guarantee is asserted on this in tests.
    pub fn bidi_local_addr(&self) -> SocketAddr {
        self.bidi.local_addr()
    }

    pub fn cdp_browser_ws_url(&self) -> String {
        self.cdp.browser_ws_url()
    }

    /// The BiDi WebSocket endpoint (the root).
    pub fn bidi_ws_url(&self) -> String {
        self.bidi.ws_url()
    }

    pub fn cdp_version_url(&self) -> String {
        self.cdp.version_url()
    }

    pub fn cdp_list_url(&self) -> String {
        self.cdp.list_url()
    }

    /// Graceful shutdown: stop both listeners, close every WS
    /// connection, drop the engine, join all three threads.
    /// Idempotent. One signal stops both sides — the shared
    /// shutdown Sender — so the first inner shutdown already
    /// breaks both serve loops; the second is a no-op signal
    /// plus its own thread join. The engine thread is joined
    /// exactly once, here, after both server threads (their
    /// states hold the last actor clones).
    pub fn shutdown(&mut self) {
        self.cdp.shutdown();
        self.bidi.shutdown();
        if let Some(handle) = self.engine_thread.take() {
            let _ = handle.join();
        }
    }

    /// Block until the server exits on its own (Ctrl-C or a
    /// protocol close on either side). Like `shutdown`, but
    /// without signalling.
    pub fn wait(&mut self) {
        self.cdp.wait();
        self.bidi.wait();
        if let Some(handle) = self.engine_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for CombinedServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpStream;

    #[test]
    fn combined_binds_loopback_only_on_both_listeners() {
        let mut server =
            CombinedServer::start(0, 0).expect("combined server starts on ephemeral ports");
        assert!(
            server.cdp_local_addr().ip().is_loopback(),
            "CDP listener binds loopback only: {}",
            server.cdp_local_addr()
        );
        assert!(
            server.bidi_local_addr().ip().is_loopback(),
            "BiDi listener binds loopback only: {}",
            server.bidi_local_addr()
        );
        assert_ne!(
            server.cdp_local_addr().port(),
            server.bidi_local_addr().port(),
            "the two listeners bind distinct ports"
        );
        // And loopback connects work on both.
        assert!(
            TcpStream::connect(("127.0.0.1", server.cdp_local_addr().port())).is_ok(),
            "CDP loopback connect works"
        );
        assert!(
            TcpStream::connect(("127.0.0.1", server.bidi_local_addr().port())).is_ok(),
            "BiDi loopback connect works"
        );
        // NOTE (plan §2.2.7): there is no negative
        // non-loopback-bind check to write — the bind address
        // is hardcoded `127.0.0.1` in both constructors, so a
        // non-loopback bind is not expressible; the bound
        // addresses above are the proof.
        server.shutdown();
    }
}
