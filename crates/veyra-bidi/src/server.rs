//! The WebDriver BiDi server (M22).
//!
//! Loopback-only (`127.0.0.1`), opt-in: no listener exists while
//! the server is off. One WebSocket connection = one session.
//! M202 H12: the endpoint carries a per-process random token
//! (`ws://127.0.0.1:{port}/session/{token}`, printed by the
//! CLI); a bare-root or wrong-token upgrade is refused 403.
//! There are NO HTTP `/json/*` endpoints (that is the CDP
//! pattern, not BiDi), so the token is not discoverable over
//! the wire — only from the CLI output / `ws_url()`. A local
//! process that can read that output can still connect; that
//! residual is recorded, not hidden.
//!
//! The server is a thin front-end on the `EngineActor` M21 built
//! (same actor, same engine thread, serial commands). It owns no
//! engine logic of its own — see `dispatch.rs`.
//!
//! Broadcast events (context created/destroyed, load) are drained
//! from the actor's broadcast channel AFTER each command's
//! response, so a `load` event never overtakes its `navigate`
//! response (the M21 ordering lesson) — with ONE exception:
//! `browsingContext.create` drains BEFORE the response, because
//! Puppeteer resolves `newPage()` by looking the new context up
//! in the map the `contextCreated` event populates, synchronously
//! after the response arrives (`UserContext.createBrowsingContext`
//! asserts the map already holds it). The announcement events a
//! command creates must precede its response; the completion
//! events must follow it. Events the session did not subscribe
//! to are never sent (`target_event_to_bidi_events` gates them).
//!
//! M141 — while the connection is idle (no command in flight),
//! broadcast events are ALSO forwarded live, the moment they
//! arrive (a third `select!` arm in the connection loop,
//! mirroring CDP's `run_connection`): an event born on an
//! engine idle tick — e.g. a worker created by a `setTimeout`
//! — used to sit in the channel until the next command, so a
//! silently polling client never saw it (worker-listing flake,
//! M129/M133/M139). The arm and the pump never race (the pump
//! owns the receiver while a command runs), and a live event
//! cannot overtake a response (responses are only sent from
//! the `msg` arm).
//!
//! M60 — the live-event pump: a command can pause the engine
//! (network interception), and the engine thread only unblocks
//! when the client answers the pause — but the client only
//! learns of the pause from the drained `FetchPaused` event,
//! and the old "drain after the response" loop never runs while
//! the command is still awaiting. So every command runs through
//! `pump_handle_text`, which mirrors the CDP server's
//! `await_with_live_events`: while the dispatch future is
//! pending, broadcast events drain live (a blocked
//! `beforeRequestSent` is sent the moment it converts;
//! everything else defers until the command completes, so the
//! response-first ordering is unchanged), and incoming
//! decision commands (`network.continueRequest` /
//! `provideResponse` / `failRequest`) are answered inline —
//! every other message arriving meanwhile is buffered for
//! replay after the command. The pump clones the session id
//! before creating the dispatch future (the future borrows the
//! live session mutably); a decision can only arrive for the
//! session that holds the pause, and that id cannot change
//! mid-pump (a `session.new`/`end` arriving meanwhile is
//! buffered, not executed).

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use veyra_devtools::actor::{EngineActor, TargetEvent};

use crate::dispatch::{
    dispatch, dispatch_network_decision, malformed_response, resolve_session_intercepts,
    target_event_to_bidi_events,
};
use crate::session::SessionStore;

/// `BidiServer` start errors.
#[derive(Debug)]
pub enum ServerError {
    Io(io::Error),
}

impl std::fmt::Display for ServerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServerError::Io(e) => write!(f, "BiDi server: {e}"),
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

/// M141: count of `Lagged` receptions on BiDi connections —
/// the tripwire for a >64-event burst while a command was
/// pumping (see the live arm in the connection loop). The
/// count is process-wide; a nonzero value is reported on
/// stderr the moment it happens, so a burst is visible
/// instead of silent.
static LAGGED_EVENTS: AtomicU64 = AtomicU64::new(0);

/// State shared by every connection task.
pub struct ServerState {
    /// The engine-thread actor (M21, reused verbatim).
    pub actor: EngineActor,
    /// Live BiDi sessions.
    pub sessions: SessionStore,
    /// `requestId` → tab id for every network request the
    /// server has announced (M59). `network.getData` carries no
    /// context — only the request id — so the routing index
    /// lives here; the bodies themselves stay in the engine's
    /// per-tab network log (the single source of truth).
    /// Request ids are process-unique (`"req-N"` / loader ids),
    /// so entries never collide; a stale entry is harmless — a
    /// later `getData` for it routes to the tab, whose log no
    /// longer has it, and the engine answers `unknown request
    /// id`.
    pub network_targets: Mutex<HashMap<String, u64>>,
    /// The sandbox-realm registry (M107): `(tab id, sandbox
    /// name)` → realm id. Sandboxed realms are named aliases
    /// onto the tab's single Boa global — NOT separate JS
    /// contexts (the honest deviation, plan §2.6). Realm ids
    /// are `realm-<tab>-<n>` (`n` = per-context counter from
    /// 1); M204 A200-M18: navigation ROTATES the id (a fresh
    /// `n`), so the destroy+create pair names two different
    /// realms, like the default realm. Browser-level, not
    /// session-level: sandboxes survive sessions and die with
    /// their browsing context.
    pub sandbox_realms: Mutex<SandboxRegistry>,
    /// M204 A200-M18: default/frame realm generations.
    /// Context id (tab or frame) → generation; the realm id
    /// is `realm-<ctx>` at generation 0 and
    /// `realm-<ctx>g<gen>` after each navigation, so a realm
    /// id never survives the document it named. The last
    /// transition per context is remembered by loader id so
    /// every connection processing the same
    /// `ContextsRecreated` broadcast emits the same
    /// destroy(old)+create(new) pair (rotation happens once).
    pub realm_generations: Mutex<RealmGenerations>,
    /// M204 A200-M16: browsing-context id → user-context id,
    /// learned from target/frame listings and lifecycle
    /// broadcasts. The subscription scope filter resolves an
    /// event's user context through this cache when the event
    /// params do not carry it.
    pub context_user_contexts: Mutex<HashMap<String, String>>,
    /// M208 A200-M19: in-flight `wait: "none"` navigations
    /// (context id → abort handle). A newer navigate for the
    /// same context aborts the pending task; if its command
    /// already reached the actor queue it still runs first
    /// and the newer navigation wins last (honest bound).
    pub pending_navigations: Mutex<HashMap<u64, tokio::task::AbortHandle>>,
    /// M245: network data collectors + collected marks.
    pub data_collectors: Mutex<crate::dispatch::DataCollectors>,
    /// M245: last known URL per browsing context (fragment
    /// navigation detection).
    pub last_urls: Mutex<HashMap<String, String>>,
    /// The worker-realm registry (M120): CDP worker target id
    /// → (owning tab id, engine worker id, owner realm id).
    /// Worker realms are REAL separate JS contexts (their own
    /// Boa runtime in the engine), created by `new Worker()`
    /// — never by `script.createRealm` (the WD has no such
    /// command; Veyra's extension keeps the honest
    /// `unsupported operation` for `dedicated-worker`). Realm
    /// ids are `realm-worker-<n>` (`n` = server-global
    /// counter from 1 — the `realm-<tab>-<n>` shape is taken
    /// by sandboxes). Browser-level, not session-level: a
    /// worker created while no client is connected is
    /// registered on demand (backfill from the engine on
    /// `getRealms` / `subscribe`, or from the `WorkerCreated`
    /// / `WorkerScriptErrors` / `WorkerConsole` broadcasts),
    /// and dies with its `WorkerDestroyed` event.
    pub worker_realms: Mutex<WorkerRegistry>,
    /// M202 H12: per-process auth token required in the WS
    /// upgrade path (`/session/{token}`).
    pub auth_token: String,
    /// Shutdown signal (watch: `send_replace`, see `shutdown()`).
    pub shutdown_tx: watch::Sender<bool>,
    /// The bound port (0 in tests).
    pub port: u16,
    /// Server start time (latency accounting, Fase 3).
    pub start: Instant,
}

/// The sandbox-realm registry (M107). One entry per
/// `(tab, sandbox name)` pair; the WD's model is get-or-create
/// (§5.1 "get or create a sandbox realm": a duplicate name
/// returns the existing realm, an empty name is `invalid
/// argument`), and the registry is keyed the same way — the
/// sandbox map is per-window and its lifetime is tied to the
/// window.
#[derive(Default)]
pub struct SandboxRegistry {
    /// (tab id, sandbox name) → realm id.
    entries: HashMap<(u64, String), String>,
    /// Tab id → next `n` to allocate (`realm-<tab>-<n>`).
    next_n: HashMap<u64, u64>,
    /// M204 A200-M18: tab id → (loader id, rotation triples)
    /// of the last navigation, for broadcast dedup.
    last_rotation: HashMap<u64, (String, Vec<(String, String, String)>)>,
}

impl SandboxRegistry {
    /// Get or create the sandbox realm for `(target_id, sandbox)`
    /// (WD §5.1). Returns `(realm_id, is_new)`.
    pub fn get_or_create(&mut self, target_id: u64, sandbox: &str) -> (String, bool) {
        if let Some(id) = self.entries.get(&(target_id, sandbox.to_string())) {
            return (id.clone(), false);
        }
        let n = *self.next_n.entry(target_id).or_insert(1);
        self.next_n.insert(target_id, n + 1);
        let id = format!("realm-{target_id}-{n}");
        self.entries
            .insert((target_id, sandbox.to_string()), id.clone());
        (id, true)
    }

    /// The realm id of a registered sandbox, if any.
    pub fn get(&self, target_id: u64, sandbox: &str) -> Option<String> {
        self.entries
            .get(&(target_id, sandbox.to_string()))
            .cloned()
    }

    /// The sandbox NAME registered as `realm-<tab>-<n>`, if
    /// any (M111 — `by_n` returns the realm id, not the name;
    /// a `realm-N-M` script target resolves back to its name
    /// through this).
    pub fn name_by_n(&self, target_id: u64, n: u64) -> Option<String> {
        let want = format!("realm-{target_id}-{n}");
        self.entries
            .iter()
            .find(|((tab, _), id)| *tab == target_id && *id == &want)
            .map(|((_, sandbox), _)| sandbox.clone())
    }

    /// The realm id registered as `realm-<tab>-<n>`, if any.
    pub fn by_n(&self, target_id: u64, n: u64) -> Option<String> {
        let want = format!("realm-{target_id}-{n}");
        self.entries
            .iter()
            .find(|((tab, _), id)| *tab == target_id && *id == &want)
            .map(|(_, id)| id.clone())
    }

    /// All sandboxes of a tab as `(sandbox name, realm id)` in
    /// registration order (ascending `n`).
    pub fn sandboxes_of(&self, target_id: u64) -> Vec<(String, String)> {
        let mut out: Vec<(String, String, u64)> = self
            .entries
            .iter()
            .filter(|((tab, _), _)| *tab == target_id)
            .filter_map(|((_, sandbox), realm)| {
                realm
                    .rsplit('-')
                    .next()?
                    .parse::<u64>()
                    .ok()
                    .map(|n| (sandbox.clone(), realm.clone(), n))
            })
            .collect();
        out.sort_by_key(|(_, _, n)| *n);
        out.into_iter().map(|(s, r, _)| (s, r)).collect()
    }

    /// Drop every sandbox of a tab, returning them in
    /// registration order. First-wins: the `Destroyed` forwarder
    /// arm runs once per connection, so the first connection to
    /// process the event takes the entries (later ones emit only
    /// the default pair) — see the eval §4.
    pub fn take_for_target(&mut self, target_id: u64) -> Vec<(String, String)> {
        let out = self.sandboxes_of(target_id);
        self.entries.retain(|(tab, _), _| *tab != target_id);
        self.next_n.remove(&target_id);
        self.last_rotation.remove(&target_id);
        out
    }

    /// M204 A200-M18: rotate every sandbox realm id of a tab
    /// on navigation — the old document's realms are gone, so
    /// the new document's get fresh ids (`n` keeps counting
    /// up, never reusing an old one). Returns
    /// `(sandbox, old id, new id)` in registration order.
    /// Deduped by `loader_id`: every connection processing
    /// the same navigation broadcast gets the same triples,
    /// and the ids rotate exactly once.
    pub fn rotate_for_target(
        &mut self,
        target_id: u64,
        loader_id: &str,
    ) -> Vec<(String, String, String)> {
        if let Some((loader, triples)) = self.last_rotation.get(&target_id) {
            if loader == loader_id {
                return triples.clone();
            }
        }
        let mut triples = Vec::new();
        for (sandbox, old) in self.sandboxes_of(target_id) {
            let n = *self.next_n.entry(target_id).or_insert(1);
            self.next_n.insert(target_id, n + 1);
            let new = format!("realm-{target_id}-{n}");
            self.entries
                .insert((target_id, sandbox.clone()), new.clone());
            triples.push((sandbox, old, new));
        }
        self.last_rotation
            .insert(target_id, (loader_id.to_string(), triples.clone()));
        triples
    }
}

/// M204 A200-M18: realm generations per browsing context
/// (tab or child frame). See `ServerState::realm_generations`.
#[derive(Default)]
pub struct RealmGenerations {
    /// Context id → current generation (absent = 0).
    generations: HashMap<u64, u64>,
    /// Context id → (loader id, old realm id, new realm id)
    /// of the last navigation transition, for broadcast dedup.
    last_transition: HashMap<u64, (String, String, String)>,
}

/// The realm id of a context at one generation: generation 0
/// keeps the historical `realm-<ctx>` shape; later documents
/// are `realm-<ctx>g<gen>` (the `g` keeps it distinct from a
/// sandbox id `realm-<tab>-<n>`).
pub fn realm_id_at(context_id: u64, generation: u64) -> String {
    if generation == 0 {
        format!("realm-{context_id}")
    } else {
        format!("realm-{context_id}g{generation}")
    }
}

impl RealmGenerations {
    /// The context's current generation (0 when never seen).
    pub fn generation(&self, context_id: u64) -> u64 {
        self.generations.get(&context_id).copied().unwrap_or(0)
    }

    /// The context's current realm id.
    pub fn current_id(&self, context_id: u64) -> String {
        realm_id_at(context_id, self.generation(context_id))
    }

    /// Record a generation learned from the engine (frame
    /// listings / lifecycle events carry it): the registry
    /// only ever moves forward.
    pub fn observe(&mut self, context_id: u64, generation: u64) {
        let entry = self.generations.entry(context_id).or_insert(0);
        if generation > *entry {
            *entry = generation;
        }
    }

    /// Advance a context to its next document's realm,
    /// returning `(old id, new id)`. Deduped by `loader_id`
    /// so the rotation happens once per navigation however
    /// many connections forward the broadcast.
    pub fn rotate(&mut self, context_id: u64, loader_id: &str) -> (String, String) {
        if let Some((loader, old, new)) = self.last_transition.get(&context_id) {
            if loader == loader_id {
                return (old.clone(), new.clone());
            }
        }
        let old = self.current_id(context_id);
        let generation = self.generation(context_id) + 1;
        self.generations.insert(context_id, generation);
        let new = realm_id_at(context_id, generation);
        self.last_transition.insert(
            context_id,
            (loader_id.to_string(), old.clone(), new.clone()),
        );
        (old, new)
    }

    /// Forget a destroyed context (its id is never reused —
    /// tab/frame ids are minted monotonically — so this is
    /// hygiene, not correctness).
    pub fn forget(&mut self, context_id: u64) {
        self.generations.remove(&context_id);
        self.last_transition.remove(&context_id);
    }
}

/// The worker-realm registry (M120). One entry per live
/// dedicated worker, keyed by its CDP target id; the realm id
/// is `realm-worker-<n>` with a server-global counter. The
/// owner realm is always the owning tab's default window realm
/// (`realm-<tab>`) — the engine computes only that id, so the
/// registry derives it from the tab id instead of storing it.
#[derive(Default)]
pub struct WorkerRegistry {
    /// CDP worker target id → (owning tab id, engine worker id).
    entries: HashMap<u64, (u64, u64)>,
    /// Realm id → CDP worker target id (reverse map, for
    /// resolving a `{realm: "realm-worker-<n>"}` target).
    by_realm: HashMap<String, u64>,
    /// Next `n` to allocate (`realm-worker-<n>`).
    next_n: u64,
}

impl WorkerRegistry {
    /// Get or create the worker realm for a CDP worker target
    /// id (M120). Returns the realm id; idempotent by target
    /// id (a second registration returns the existing id —
    /// the backfill and the broadcast paths must agree).
    pub fn get_or_create(&mut self, target_id: u64, tab_id: u64, worker_id: u64) -> String {
        if let Some(realm) = self.realm_for_target(target_id) {
            return realm;
        }
        self.next_n += 1;
        let realm = format!("realm-worker-{}", self.next_n);
        self.entries.insert(target_id, (tab_id, worker_id));
        self.by_realm.insert(realm.clone(), target_id);
        realm
    }

    /// The realm id of a registered worker target, if any.
    pub fn realm_for_target(&self, target_id: u64) -> Option<String> {
        self.by_realm
            .iter()
            .find(|(_, t)| **t == target_id)
            .map(|(r, _)| r.clone())
    }

    /// The realm id of a registered worker, by its (owning
    /// tab, engine worker) pair, if any. The evaluate /
    /// callFunction paths know the pair (from
    /// `target_worker`) but not the CDP target id.
    pub fn realm_for_worker(&self, tab_id: u64, worker_id: u64) -> Option<String> {
        self.entries
            .iter()
            .find(|(_, (tab, worker))| *tab == tab_id && *worker == worker_id)
            .and_then(|(target, _)| self.realm_for_target(*target))
    }

    /// The (owning tab id, engine worker id, CDP target id)
    /// behind a realm id, if any.
    pub fn by_realm(&self, realm: &str) -> Option<(u64, u64, u64)> {
        let target_id = *self.by_realm.get(realm)?;
        let (tab_id, worker_id) = self.entries.get(&target_id)?;
        Some((*tab_id, *worker_id, target_id))
    }

    /// The (owning tab id, engine worker id) behind a CDP
    /// worker target id, if any.
    pub fn by_target(&self, target_id: u64) -> Option<(u64, u64)> {
        self.entries.get(&target_id).copied()
    }

    /// All workers of a tab as `(realm id, owner realm id)` in
    /// registration order (ascending `n`).
    pub fn workers_of(&self, tab_id: u64) -> Vec<(String, String)> {
        let mut out: Vec<(String, u64)> = self
            .by_realm
            .iter()
            .filter_map(|(realm, target)| {
                let (tab, _) = self.entries.get(target)?;
                if *tab != tab_id {
                    return None;
                }
                realm
                    .strip_prefix("realm-worker-")?
                    .parse::<u64>()
                    .ok()
                    .map(|n| (realm.clone(), n))
            })
            .collect();
        out.sort_by_key(|(_, n)| *n);
        out.into_iter()
            .map(|(realm, _)| (realm, format!("realm-{tab_id}")))
            .collect()
    }

    /// Drop a worker by CDP target id, returning its realm id
    /// (if any). First-wins across connections (like
    /// `take_for_target` for sandboxes).
    pub fn remove(&mut self, target_id: u64) -> Option<String> {
        let realm = self.realm_for_target(target_id)?;
        self.entries.remove(&target_id);
        self.by_realm.remove(&realm);
        Some(realm)
    }
}

impl ServerState {
    /// A state for unit tests: a real engine thread (detached —
    /// it exits when the last actor clone drops) on a dummy URL.
    #[cfg(test)]
    pub fn test_state() -> Arc<ServerState> {
        let (events_tx, _) = broadcast::channel::<TargetEvent>(16);
        let (shutdown_tx, _) = watch::channel(false);
        let (actor, handle) =
            EngineActor::start("ws://127.0.0.1:0/".to_string(), events_tx);
        // Detached: the engine thread exits on its own once the
        // actor channel closes (all clones dropped).
        drop(handle);
        Arc::new(ServerState {
            actor,
            sessions: SessionStore::new(),
            network_targets: Mutex::new(HashMap::new()),
            sandbox_realms: Mutex::new(SandboxRegistry::default()),
            realm_generations: Mutex::new(RealmGenerations::default()),
            context_user_contexts: Mutex::new(HashMap::new()),
            pending_navigations: Mutex::new(HashMap::new()),
            data_collectors: Mutex::new(crate::dispatch::DataCollectors::default()),
            last_urls: Mutex::new(HashMap::new()),
            worker_realms: Mutex::new(WorkerRegistry::default()),
            auth_token: veyra_core::random_token(),
            shutdown_tx,
            port: 0,
            start: Instant::now(),
        })
    }
}

/// A running BiDi server: the handle the CLI holds.
pub struct BidiServer {
    port: u16,
    auth_token: String,
    local_addr: SocketAddr,
    shutdown_tx: watch::Sender<bool>,
    server_thread: Option<JoinHandle<()>>,
}

impl BidiServer {
    /// Bind `127.0.0.1:{port}` (`port = 0` picks an ephemeral
    /// port), spawn the engine thread and the server thread, and
    /// return. The engine starts with ONE blank page
    /// (`about:blank`, tab 1) — same as the CDP server.
    pub fn start(port: u16) -> Result<Self, ServerError> {
        let std_listener = std::net::TcpListener::bind(("127.0.0.1", port))?;
        std_listener.set_nonblocking(true)?;
        let local: SocketAddr = std_listener.local_addr()?;
        debug_assert!(
            local.ip().is_loopback(),
            "BiDi must bind loopback only"
        );
        let port = local.port();
        let _ = NEXT_SERVER_ID.fetch_add(1, Ordering::Relaxed);
        let auth_token = veyra_core::random_token();
        let ws_url = format!("ws://127.0.0.1:{port}/session/{auth_token}");
        let (events_tx, _) = broadcast::channel::<TargetEvent>(64);
        let (shutdown_tx, _) = watch::channel(false);
        let (actor, engine_thread) = EngineActor::start(ws_url, events_tx.clone());
        let state = Arc::new(ServerState {
            actor,
            sessions: SessionStore::new(),
            network_targets: Mutex::new(HashMap::new()),
            sandbox_realms: Mutex::new(SandboxRegistry::default()),
            realm_generations: Mutex::new(RealmGenerations::default()),
            context_user_contexts: Mutex::new(HashMap::new()),
            pending_navigations: Mutex::new(HashMap::new()),
            data_collectors: Mutex::new(crate::dispatch::DataCollectors::default()),
            last_urls: Mutex::new(HashMap::new()),
            worker_realms: Mutex::new(WorkerRegistry::default()),
            auth_token: auth_token.clone(),
            shutdown_tx: shutdown_tx.clone(),
            port,
            start: Instant::now(),
        });
        let server_thread =
            std::thread::spawn(move || serve(std_listener, state, Some(engine_thread)));
        Ok(BidiServer {
            port,
            auth_token,
            local_addr: local,
            shutdown_tx,
            server_thread: Some(server_thread),
        })
    }

    /// The shared half of a combined CDP+BiDi server (M122):
    /// bind `127.0.0.1:{port}` and spawn the server thread on an
    /// engine and shutdown channel created elsewhere (the CDP
    /// side's `start_shared`) instead of starting a second
    /// engine. The caller passes the actor itself — no clone is
    /// retained here beyond the one moved into the state — so
    /// the engine thread exits when both servers have drained
    /// and dropped their states. There is no events-channel
    /// parameter: the actor already carries the broadcast
    /// Sender, and the BiDi state holds no Sender of its own
    /// (contrast the CDP state, which does). No
    /// `NEXT_SERVER_ID` mint here (contrast `start`, which
    /// mints and discards one): the combined browser id is
    /// minted once, on the CDP side. The server thread is
    /// spawned with NO engine handle (`serve` gets `None`):
    /// the combined handle owns the single engine thread and
    /// joins it exactly once.
    pub fn start_with_actor(
        port: u16,
        actor: EngineActor,
        shutdown_tx: watch::Sender<bool>,
    ) -> Result<Self, ServerError> {
        let std_listener = std::net::TcpListener::bind(("127.0.0.1", port))?;
        std_listener.set_nonblocking(true)?;
        let local: SocketAddr = std_listener.local_addr()?;
        debug_assert!(
            local.ip().is_loopback(),
            "BiDi must bind loopback only"
        );
        let port = local.port();
        let auth_token = veyra_core::random_token();
        let state = Arc::new(ServerState {
            actor,
            sessions: SessionStore::new(),
            network_targets: Mutex::new(HashMap::new()),
            sandbox_realms: Mutex::new(SandboxRegistry::default()),
            realm_generations: Mutex::new(RealmGenerations::default()),
            context_user_contexts: Mutex::new(HashMap::new()),
            pending_navigations: Mutex::new(HashMap::new()),
            data_collectors: Mutex::new(crate::dispatch::DataCollectors::default()),
            last_urls: Mutex::new(HashMap::new()),
            worker_realms: Mutex::new(WorkerRegistry::default()),
            auth_token: auth_token.clone(),
            shutdown_tx: shutdown_tx.clone(),
            port,
            start: Instant::now(),
        });
        let server_thread =
            std::thread::spawn(move || serve(std_listener, state, None));
        Ok(BidiServer {
            port,
            auth_token,
            local_addr: local,
            shutdown_tx,
            server_thread: Some(server_thread),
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

    /// The WebSocket endpoint clients connect to — carries
    /// the per-process auth token (M202 H12). This is the URL
    /// the CLI prints; guessing the bare root is refused.
    pub fn ws_url(&self) -> String {
        format!("ws://127.0.0.1:{}/session/{}", self.port, self.auth_token)
    }

    /// Graceful shutdown: stop the listener, close every WS
    /// connection, drop the engine, join both threads. Idempotent.
    ///
    /// `send_replace` (not `send`): the M21 lesson — `send`
    /// DROPS the value when no receiver exists yet, and
    /// `serve_async` subscribes on the server thread, so a fast
    /// `shutdown()` right after `start()` would lose the signal
    /// and the server would run forever.
    pub fn shutdown(&mut self) {
        self.shutdown_tx.send_replace(true);
        if let Some(handle) = self.server_thread.take() {
            let _ = handle.join();
        }
    }

    /// Block until the server exits on its own (Ctrl-C or
    /// `browser.close`). Like `shutdown`, but without signalling.
    pub fn wait(&mut self) {
        if let Some(handle) = self.server_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for BidiServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// The server thread: a current-thread tokio runtime serving the
/// listener until shutdown, then draining connections and joining
/// the engine thread — unless `engine_thread` is `None`
/// (combined mode, M122: the combined handle owns the single
/// engine thread and joins it exactly once).
fn serve(
    std_listener: std::net::TcpListener,
    state: Arc<ServerState>,
    engine_thread: Option<JoinHandle<()>>,
) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("BiDi tokio runtime builds");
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
                            run_connection(stream, s).await;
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

/// One WebSocket connection: one session. Reads BiDi commands,
/// dispatches them, writes replies (+ events, Fase 1). An error
/// reply is still a reply — the connection stays up after it.
async fn run_connection(stream: TcpStream, state: Arc<ServerState>) {
    let _ = stream.set_nodelay(true); // M91: Nagle/delayed-ACK on the BiDi WebSocket (M90 §5).
    // M201 H12: Host/Origin loopback check at upgrade.
    let ws = match tokio_tungstenite::accept_hdr_async(
        stream,
        |request: &tokio_tungstenite::tungstenite::handshake::server::Request,
         response: tokio_tungstenite::tungstenite::handshake::server::Response| {
            let headers: Vec<(String, String)> = request
                .headers()
                .iter()
                .map(|(name, value)| {
                    (
                        name.as_str().to_string(),
                        value.to_str().unwrap_or("").to_string(),
                    )
                })
                .collect();
            // M202 H12: token auth — the upgrade path must be
            // exactly /session/{token}. Bare root / wrong
            // token: 403, same as a bad Host/Origin.
            let path_ok = request.uri().path()
                == format!("/session/{}", state.auth_token);
            if path_ok && veyra_core::loopback_headers_ok(&headers) {
                Ok(response)
            } else {
                let mut error =
                    tokio_tungstenite::tungstenite::handshake::server::ErrorResponse::new(
                        Some("forbidden host or origin".to_string()),
                    );
                *error.status_mut() =
                    tokio_tungstenite::tungstenite::http::StatusCode::FORBIDDEN;
                Err(error)
            }
        },
    )
    .await
    {
        Ok(ws) => ws,
        Err(_) => return, // Not a WebSocket upgrade; nothing to do.
    };
    let (mut sink, mut source) = ws.split();
    // The connection's live session id (`None` until `session.new`).
    let mut session: Option<String> = None;
    // Broadcast receiver: the actor's events (context created /
    // destroyed, load). M141: they are forwarded live while the
    // connection is idle (the third `select!` arm below) AND
    // drained after each command's response (see the drain
    // below). Created here, so only events from this connection
    // onward are seen.
    let mut events_rx = state.actor.events();
    // Shutdown ends the connection: without this, `serve` waits
    // forever for connections to drain while the client still
    // holds the socket open — the Fase 3 hang (every test's
    // `server.shutdown()` joined a thread waiting on a
    // connection that would never close). Same shape as the CDP
    // server (`veyra-devtools/src/server.rs`, `run_connection`).
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    loop {
        // A connection accepted in the same poll round as the
        // shutdown signal subscribes AFTER the value was stored,
        // so `changed()` would never fire for it — the loop-top
        // read is the only thing that ends it (M21's lesson).
        if *shutdown_rx.borrow() {
            break;
        }
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            msg = source.next() => {
                let Some(msg) = msg else { break };
                let msg = match msg {
                    Ok(m) => m,
                    Err(_) => break,
                };
                match msg {
                    Message::Text(text) => {
                        // M60: a command may pause the engine
                        // (interception) — its pump answers
                        // decisions inline and buffers other
                        // messages; each buffered message replays
                        // here in arrival order, and may itself
                        // buffer more (the queue drains before
                        // the next socket read).
                        let mut queue: VecDeque<String> = VecDeque::from([text.to_string()]);
                        let mut failed = false;
                        while let Some(text) = queue.pop_front() {
                            let (frames, events_first, buffered, deferred, pump_failed) =
                                pump_handle_text(
                                    &state,
                                    &mut session,
                                    &text,
                                    &mut events_rx,
                                    &mut sink,
                                    &mut source,
                                    &mut shutdown_rx,
                                )
                                .await;
                            if pump_failed {
                                failed = true;
                                break;
                            }
                            // Exception to the response-first rule
                            // (see the module docs): a
                            // `browsingContext.create` announces
                            // its context with events, and the
                            // client resolves the new page from
                            // the map those events populate — the
                            // events must be on the wire BEFORE
                            // the response. The pump's deferred
                            // events are the command's own
                            // (consumed during the pump), so they
                            // go first here too, then the live
                            // channel drain, then the response.
                            if events_first {
                                for ev in &deferred {
                                    if sink
                                        .send(Message::Text(ev.to_text().into()))
                                        .await
                                        .is_err()
                                    {
                                        failed = true;
                                        break;
                                    }
                                }
                                if !failed {
                                    failed = drain_broadcast_events(
                                        &state, &session, &mut events_rx, &mut sink,
                                    )
                                    .await;
                                }
                            }
                            if !failed {
                                for frame in frames {
                                    if sink.send(Message::Text(frame.into())).await.is_err() {
                                        failed = true;
                                        break;
                                    }
                                }
                            }
                            // The normal drain: the events the
                            // command caused (e.g. `LoadFired`
                            // from a navigate) must not overtake
                            // the response. The pump's deferred
                            // events are older than anything
                            // still in the channel, so they go
                            // first; when `events_first` drained
                            // already, the channel is empty and
                            // this is a no-op.
                            if !failed && !events_first {
                                for ev in &deferred {
                                    if sink
                                        .send(Message::Text(ev.to_text().into()))
                                        .await
                                        .is_err()
                                    {
                                        failed = true;
                                        break;
                                    }
                                }
                            }
                            if !failed {
                                failed = drain_broadcast_events(
                                    &state, &session, &mut events_rx, &mut sink,
                                )
                                .await;
                            }
                            if failed {
                                break;
                            }
                            for b in buffered {
                                queue.push_back(b);
                            }
                        }
                        if failed {
                            break;
                        }
                    }
                    Message::Binary(_) => {
                        // BiDi is a text protocol; binary frames are
                        // ignored, never a transport error.
                        continue;
                    }
                    Message::Ping(payload) => {
                        if sink.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Message::Pong(_) | Message::Frame(_) => continue,
                    Message::Close(_) => break,
                }
            }
            event = events_rx.recv() => {
                // M141: forward broadcast events live while idle
                // (CDP shape — `run_connection` has the same arm).
                // Without this, an event born while no command is
                // in flight — e.g. a worker created by a
                // `setTimeout` on an engine tick — sat in the
                // channel until the next command, and a silently
                // polling client never saw it (worker-listing
                // flake, M129/M133/M139). The pump owns the
                // receiver while a command runs, so this arm and
                // the pump never race; responses are only sent
                // from the `msg` arm, so a live event cannot
                // overtake one. Same mapping as the drain path
                // (`target_event_to_bidi_events`), same session
                // filter, no new event construction.
                match event {
                    Ok(event) => {
                        let mut failed = false;
                        for ev in target_event_to_bidi_events(&state, &session, &event) {
                            if sink.send(Message::Text(ev.to_text().into())).await.is_err() {
                                failed = true;
                                break;
                            }
                        }
                        if failed {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        // Same as CDP: the client can re-fetch
                        // state via `getTree` / `getRealms`.
                        // Tripwire: the cap is 64 and this arm
                        // drains promptly, so a lag means a
                        // >64-event burst while a command was
                        // pumping — count it instead of silently
                        // dropping.
                        let n = LAGGED_EVENTS.fetch_add(1, Ordering::Relaxed) + 1;
                        eprintln!(
                            "[m141] BiDi connection lagged, skipped {skipped} events (total {n})"
                        );
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
    // The session dies with the connection — fail-open first:
    // every pending pause resolves to Continue and every
    // armed target is disarmed, so the engine thread never
    // blocks on a pause whose session is gone. Last, the
    // session's preload scripts are pruned (M117) — a later
    // session never sees them, even when the client disconnects
    // without sending `session.end`.
    if let Some(id) = session.take() {
        let _ = resolve_session_intercepts(&state, &id);
        state.sessions.end(&id);
        let _ = state.actor.clear_emulation_session(id.clone()).await;
        let _ = state.actor.remove_init_scripts_of_session(id).await;
    }
}

/// Drain pending broadcast events into `sink` (one text frame
/// per translated BiDi event). Returns `true` when the sink
/// failed and the connection must end. A lagged receiver just
/// skips the missed events — the client can re-fetch state via
/// `getTree`.
async fn drain_broadcast_events(
    state: &Arc<ServerState>,
    session: &Option<String>,
    events_rx: &mut broadcast::Receiver<TargetEvent>,
    sink: &mut SplitSink<WebSocketStream<TcpStream>, Message>,
) -> bool {
    loop {
        match events_rx.try_recv() {
            Ok(event) => {
                let bidi_events = target_event_to_bidi_events(state, session, &event);
                for ev in bidi_events {
                    if sink
                        .send(Message::Text(ev.to_text().into()))
                        .await
                        .is_err()
                    {
                        return true;
                    }
                }
            }
            Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
            Err(_) => break,
        }
    }
    false
}

/// Handle one text message: parse, dispatch, return the frames
/// to send (the reply first, then any events — one JSON value
/// per WebSocket frame) plus whether this command's broadcast
/// events must precede the reply (`browsingContext.create`
/// only — see the module docs). A malformed message gets an
/// `invalid argument` error (with the id echoed when one was
/// parseable) — and the connection stays up.
async fn handle_text(
    state: &Arc<ServerState>,
    session: &mut Option<String>,
    text: &str,
) -> (Vec<String>, bool) {
    let parsed: Result<serde_json::Value, _> = serde_json::from_str(text);
    let value = match parsed {
        Ok(v) => v,
        Err(_) => return (vec![malformed_response().to_string()], false),
    };
    let Some(method) = value.get("method").and_then(|m| m.as_str()) else {
        // No usable method — echo the id when one exists.
        let mut resp = malformed_response();
        if let Some(id) = value.get("id") {
            resp["id"] = id.clone();
        }
        return (vec![resp.to_string()], false);
    };
    let id = value.get("id").cloned().unwrap_or(serde_json::Value::Null);
    let params = value.get("params").cloned().unwrap_or(serde_json::Value::Null);
    let (response, events) = dispatch(state, session, id, method, &params).await;
    // Events (Fase 1) go out right after the reply — except a
    // successful `browsingContext.create`, whose announcement
    // events must precede it (Puppeteer's `newPage()` resolves
    // the context from the map the event populates).
    let events_first = method == "browsingContext.create"
        && response.get("type").and_then(|t| t.as_str()) == Some("success");
    let mut frames = vec![response.to_string()];
    for event in events {
        frames.push(event.to_text());
    }
    (frames, events_first)
}

/// Whether a BiDi method is a network-interception decision
/// (M60): answered inline while a command is pumping, because
/// the decision is what unblocks the command.
fn is_network_decision(method: &str) -> bool {
    matches!(
        method,
        "network.continueRequest"
            | "network.continueResponse"
            | "network.continueWithAuth"
            | "network.provideResponse"
            | "network.failRequest"
            // M245: the dialog decision unblocks the command
            // exactly like a network pause decision.
            | "browsingContext.handleUserPrompt"
    )
}

/// Parse one text frame into its `(id, method, params)`, or
/// `None` when it is not a well-formed BiDi command object.
/// Used only to ROUTE a message arriving mid-pump — the
/// message itself is still dispatched (or replayed) through
/// the normal path, so its reply keeps the old shape
/// (including malformed messages).
fn parse_command(text: &str) -> Option<(Value, String, Value)> {
    let value: Value = serde_json::from_str(text).ok()?;
    let method = value.get("method")?.as_str()?.to_string();
    let id = value.get("id").cloned().unwrap_or(Value::Null);
    let params = value.get("params").cloned().unwrap_or(Value::Null);
    Some((id, method, params))
}

/// Run one command through the live-event pump (M60) — see
/// the module docs. Returns the frames to send (the reply
/// first, then the command's own events — exactly
/// `handle_text`'s contract), the `events_first` flag, the
/// messages buffered during the pump (arrival order, to replay
/// through `handle_text`), the broadcast events consumed
/// during the pump but deferred until after the response, and
/// whether the sink failed (the connection must end).
async fn pump_handle_text(
    state: &Arc<ServerState>,
    session: &mut Option<String>,
    text: &str,
    events_rx: &mut broadcast::Receiver<TargetEvent>,
    sink: &mut SplitSink<WebSocketStream<TcpStream>, Message>,
    source: &mut futures_util::stream::SplitStream<WebSocketStream<TcpStream>>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> (
    Vec<String>,
    bool,
    Vec<String>,
    Vec<crate::protocol::BidiEvent>,
    bool,
) {
    // The dispatch future borrows the live session mutably, so
    // the pump works from a snapshot of the session id (the id
    // cannot change mid-pump — a `session.new`/`end` arriving
    // meanwhile is buffered, not executed).
    let session_snapshot = session.clone();
    let dispatch_future = handle_text(state, session, text);
    tokio::pin!(dispatch_future);
    let mut buffered: Vec<String> = Vec::new();
    let mut deferred: Vec<crate::protocol::BidiEvent> = Vec::new();
    // Once the broadcast channel closes (or the client goes
    // away), stop pumping and await the dispatch future
    // directly — nothing can answer a pause then.
    let mut pumping = true;
    let (frames, events_first) = loop {
        if !pumping {
            break dispatch_future.await;
        }
        tokio::select! {
            biased;
            result = &mut dispatch_future => break result,
            event = events_rx.recv() => {
                match event {
                    Ok(ev) => {
                        let bidi_events =
                            target_event_to_bidi_events(state, &session_snapshot, &ev);
                        let has_blocked = batch_has_blocked_event(&bidi_events);
                        if has_blocked {
                            // Flush what this pump deferred
                            // earlier first, in order (M64): those
                            // events arrived BEFORE the pause, and
                            // the blocked batch must not overtake
                            // them. `browsingContext.navigationStarted`
                            // is the load-bearing case — the driver
                            // creates the Navigation from it and
                            // only adopts requests that arrive
                            // after, so a blocked event sent ahead
                            // of it leaves the navigation
                            // requestless and `page.goto()` resolves
                            // to null. (Latent since M60 — no
                            // earlier gate read `goto()`'s return
                            // value after a paused navigation.)
                            let flushed: Vec<crate::protocol::BidiEvent> =
                                deferred.drain(..).collect();
                            for d in flushed {
                                if sink
                                    .send(Message::Text(d.to_text().into()))
                                    .await
                                    .is_err()
                                {
                                    return (vec![], false, buffered, deferred, true);
                                }
                            }
                            for ev in bidi_events {
                                if sink
                                    .send(Message::Text(ev.to_text().into()))
                                    .await
                                    .is_err()
                                {
                                    return (vec![], false, buffered, deferred, true);
                                }
                            }
                        } else {
                            deferred.extend(bidi_events);
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        // A lagged receiver just skips the
                        // missed events — the client can
                        // re-fetch state via `getTree`.
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        pumping = false;
                    }
                }
            }
            msg = source.next() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        match parse_command(&text) {
                            Some((id, method, params))
                                if is_network_decision(&method) =>
                            {
                                // The decision that unblocks the
                                // command: answer it inline, now.
                                let resp = dispatch_network_decision(
                                    state,
                                    &session_snapshot,
                                    &id,
                                    &method,
                                    &params,
                                );
                                if sink
                                    .send(Message::Text(resp.to_string().into()))
                                    .await
                                    .is_err()
                                {
                                    return (vec![], false, buffered, deferred, true);
                                }
                            }
                            _ => buffered.push(text.to_string()),
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if sink.send(Message::Pong(payload)).await.is_err() {
                            return (vec![], false, buffered, deferred, true);
                        }
                    }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                        // The client went away mid-command:
                        // fail-open its interception state (a
                        // paused engine thread resolves to
                        // Continue) and stop pumping; the
                        // dispatch future completes on its own
                        // and the caller breaks on the failed
                        // send.
                        if let Some(id) = session_snapshot.as_ref() {
                            let _ = resolve_session_intercepts(state, id);
                        }
                        pumping = false;
                    }
                    Some(Ok(_)) => {}
                }
            }
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    // Same fail-open as the client going away.
                    if let Some(id) = session_snapshot.as_ref() {
                        let _ = resolve_session_intercepts(state, id);
                    }
                    pumping = false;
                }
            }
        }
    };
    (frames, events_first, buffered, deferred, false)
}

/// Whether a converted event batch contains a blocked network
/// event (M60/M61/M64). A batch containing one goes live IN FULL,
/// in order, the moment it converts: the client cannot answer a
/// pause it never sees, and the batch's earlier events are
/// prerequisites of the blocked one (the held
/// `beforeRequestSent` the response/auth-pause arms flush — the
/// driver creates the Request from it, so deferring it past the
/// blocked event would make the blocked event unroutable). A
/// batch with no blocked event defers until the command
/// completes, preserving the response-first ordering. (M64:
/// `authRequired` joins the list — leaving it out deadlocks a
/// paused navigate exactly the way an unlisted
/// `responseStarted` did in M61.)
fn batch_has_blocked_event(bidi_events: &[crate::protocol::BidiEvent]) -> bool {
    bidi_events.iter().any(|ev| {
        // M245: a user prompt must reach the client live or
        // the blocked command can never be answered.
        ev.method == "browsingContext.userPromptOpened"
            || ((ev.method == "network.beforeRequestSent"
            || ev.method == "network.responseStarted"
            || ev.method == "network.authRequired")
            && ev.params.get("isBlocked").and_then(|v| v.as_bool()) == Some(true))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_has_blocked_event_covers_all_three_pause_types() {
        use crate::protocol::BidiEvent;
        // M64: a blocked `authRequired` must go live — the
        // original predicate listed only `beforeRequestSent` and
        // `responseStarted`, so an auth pause sat in `deferred`
        // until the navigate completed, and the navigate could
        // only complete after the decision the client never saw.
        let blocked = |method: &str| {
            BidiEvent::new(method, serde_json::json!({ "isBlocked": true }))
        };
        let unblocked = |method: &str| {
            BidiEvent::new(method, serde_json::json!({ "isBlocked": false }))
        };
        assert!(batch_has_blocked_event(&[blocked(
            "network.beforeRequestSent"
        )]));
        assert!(batch_has_blocked_event(&[blocked(
            "network.responseStarted"
        )]));
        assert!(batch_has_blocked_event(&[blocked(
            "network.authRequired"
        )]));
        // The auth arm's real batch: a held (unblocked) RWS
        // followed by the blocked authRequired — live in full.
        assert!(batch_has_blocked_event(&[
            unblocked("network.beforeRequestSent"),
            blocked("network.authRequired"),
        ]));
        assert!(!batch_has_blocked_event(&[unblocked(
            "network.beforeRequestSent"
        )]));
        assert!(!batch_has_blocked_event(&[unblocked(
            "network.responseStarted"
        )]));
        assert!(!batch_has_blocked_event(&[BidiEvent::new(
            "browsingContext.load",
            serde_json::json!({}),
        )]));
    }

    #[test]
    fn network_decisions_are_the_five_commands() {
        // M61: `continueResponse` must be answered inline while
        // a command is pumping — otherwise a decision sent while
        // a navigate is in flight is buffered instead of
        // answered, and the navigate deadlocks (the M60 pump
        // lesson). M64 adds `continueWithAuth` for the same
        // reason: a paused navigate awaits the auth decision.
        // The other three are the M60 set.
        for method in [
            "network.continueRequest",
            "network.continueResponse",
            "network.continueWithAuth",
            "network.provideResponse",
            "network.failRequest",
        ] {
            assert!(is_network_decision(method), "{method} is a decision");
        }
        assert!(!is_network_decision("network.addIntercept"));
        assert!(!is_network_decision("network.getData"));
        assert!(!is_network_decision("browsingContext.navigate"));
    }
}
