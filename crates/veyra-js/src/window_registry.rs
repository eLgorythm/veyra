//! Cross-tab `WindowProxy` bookkeeping (M217, candidate E tier
//! whitelist): the registry every tab runtime of one engine
//! shares (`Rc`), installed by the engine into each runtime's
//! `SharedDocState` — the seam the post-M216 brief identified
//! (`FrameRegistry` is per-tab; a popup is another tab with its
//! own runtime, invisible to the opener's frame registry).
//!
//! Pure data, no Boa: the engine seam uses it in both builds
//! (the `FrameRegistry` shape), only the proxy/bindings are
//! Boa. An entry is minted synchronously by `window.open` in
//! the opener realm (so the binding can return a proxy before
//! the popup tab exists), then bound to its tab id by the
//! engine drain (`open_popup`). Anchor/form popups get their
//! entry at drain time. `closed` flips when the tab closes
//! (engine) or when script calls `close()` (binding, with the
//! close request queued for the engine drain).
//!
//! Whitelist tier ONLY: entries carry name/url/closed/opener
//! and message queues — never a document root or a runtime
//! handle another realm could evaluate in. `w.document`
//! same-origin is a separate tier (context isolation, thesis
//! angle 7) and is deliberately not representable here.

use std::collections::{HashMap, VecDeque};

use crate::indexed_db::IdbValue;

/// One top-level browsing context (tab) as other tabs may see
/// it through the whitelist.
#[derive(Debug, Clone)]
pub struct WindowEntry {
    /// Engine tab id once the drain created/reused the tab;
    /// `None` between `window.open` and the drain, and forever
    /// if the popup was dropped (tab cap, opener gone).
    pub tab_id: Option<u64>,
    /// Browser context the tab lives in (named-target reuse is
    /// scoped to it — a name must never resolve across
    /// contexts). Set at mint time from the opener realm, or
    /// by the engine for anchor/form popups.
    pub context_id: Option<String>,
    /// `window.name` (named target, or script-assigned).
    pub name: String,
    /// Current document URL (engine-synced at setup; the
    /// pending target URL before the drain).
    pub url: String,
    /// Effective origin for whitelist checks: the serialized
    /// origin of `url`, except `about:blank` inherits the
    /// opener's origin (creator origin, like frames).
    pub origin: String,
    pub closed: bool,
    /// The opener window's registry id (`window.opener`);
    /// `None` for ordinary tabs and `noopener` popups.
    pub opener: Option<u64>,
}

/// One queued cross-tab `postMessage` delivery (M217): cloned
/// payload + sender identity, drained by the TARGET realm's
/// tick (the M191 frame-message shape, keyed by window id).
pub struct TabWindowMessage {
    pub target_window: u64,
    pub source_window: u64,
    pub origin: String,
    pub data: IdbValue,
    pub ports: Vec<u64>,
}

/// A deferred window operation script asked for, drained by
/// the engine (never inline from a binding — the engine is
/// mid-evaluation when JS runs).
#[derive(Debug, Clone)]
pub enum WindowRequest {
    Close(u64),
    Focus(u64),
    Navigate(u64, String),
}

/// One live `BroadcastChannel` object (M221): registered by
/// its owning realm, addressed by (browser context, origin,
/// name). Pure data like the rest of this registry — the JS
/// wrapper + listeners live in the owner realm, keyed by id.
pub struct BroadcastEntry {
    pub context_id: Option<String>,
    pub origin: String,
    pub name: String,
    /// `HostState::host_id` of the realm that constructed it;
    /// only that realm's tick drains its queue.
    pub owner_host: u64,
    pub closed: bool,
    pub queue: VecDeque<(String, IdbValue)>,
}

#[derive(Default)]
pub struct WindowRegistry {
    pub windows: HashMap<u64, WindowEntry>,
    /// Tab id -> window id (bound entries only).
    pub by_tab: HashMap<u64, u64>,
    pub next_id: u64,
    pub pending_messages: VecDeque<TabWindowMessage>,
    pub requests: VecDeque<WindowRequest>,
    pub broadcast_channels: HashMap<u64, BroadcastEntry>,
    pub next_bc_id: u64,
}

/// Cap on retained entries: closed popups stay addressable
/// (`w.closed === true` must keep answering), but a page
/// looping `window.open`/`close` must not grow the registry
/// without bound. Oldest closed entries are pruned past the
/// cap (their proxies then read as closed with empty name —
/// the honest end state of a pruned handle).
pub const MAX_WINDOW_ENTRIES: usize = 1024;
/// Cap on queued cross-tab messages / requests per drain
/// cycle (a `postMessage` loop drops past the cap).
pub const MAX_PENDING_WINDOW_MESSAGES: usize = 1024;

impl WindowRegistry {
    pub fn new() -> Self {
        WindowRegistry::default()
    }

    /// Mint a fresh entry and return its id (ids start at 1;
    /// 0 is never a window).
    pub fn mint(&mut self, entry: WindowEntry) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        if let Some(tab_id) = entry.tab_id {
            self.by_tab.insert(tab_id, id);
        }
        self.windows.insert(id, entry);
        self.prune();
        id
    }

    fn prune(&mut self) {
        while self.windows.len() > MAX_WINDOW_ENTRIES {
            let Some(oldest_closed) = self
                .windows
                .iter()
                .filter(|(_, e)| e.closed)
                .map(|(id, _)| *id)
                .min()
            else {
                break;
            };
            if let Some(entry) = self.windows.remove(&oldest_closed) {
                if let Some(tab_id) = entry.tab_id {
                    self.by_tab.remove(&tab_id);
                }
            }
        }
    }

    pub fn get(&self, id: u64) -> Option<&WindowEntry> {
        self.windows.get(&id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut WindowEntry> {
        self.windows.get_mut(&id)
    }

    /// The entry bound to a tab, if any.
    pub fn id_of_tab(&self, tab_id: u64) -> Option<u64> {
        self.by_tab.get(&tab_id).copied()
    }

    /// Bind an entry to its tab (engine drain).
    pub fn bind_tab(&mut self, id: u64, tab_id: u64) {
        if let Some(entry) = self.windows.get_mut(&id) {
            entry.tab_id = Some(tab_id);
            self.by_tab.insert(tab_id, id);
        }
    }

    /// Mark the entry bound to `tab_id` closed (tab closed).
    pub fn mark_tab_closed(&mut self, tab_id: u64) {
        if let Some(id) = self.by_tab.remove(&tab_id) {
            if let Some(entry) = self.windows.get_mut(&id) {
                entry.closed = true;
                entry.tab_id = None;
            }
        }
    }

    /// Named-target reuse lookup: a live (not closed) entry
    /// with this name in this browser context. `_`-prefixed
    /// names are keywords, never named contexts.
    pub fn find_named(&self, context_id: Option<&str>, name: &str) -> Option<u64> {
        if name.is_empty() || name.starts_with('_') {
            return None;
        }
        self.windows
            .iter()
            .filter(|(_, e)| {
                !e.closed
                    && e.name == name
                    && e.context_id.as_deref() == context_id
            })
            .map(|(id, _)| *id)
            .min()
    }

    pub fn queue_message(&mut self, message: TabWindowMessage) {
        if self.pending_messages.len() < MAX_PENDING_WINDOW_MESSAGES {
            self.pending_messages.push_back(message);
        }
    }

    pub fn queue_request(&mut self, request: WindowRequest) {
        if self.requests.len() < MAX_PENDING_WINDOW_MESSAGES {
            self.requests.push_back(request);
        }
    }

    /// Take the messages addressed to `window_id`, leaving
    /// the rest queued (target tick drain).
    pub fn take_messages_for(&mut self, window_id: u64) -> Vec<TabWindowMessage> {
        let mut mine = Vec::new();
        let mut rest = VecDeque::new();
        while let Some(message) = self.pending_messages.pop_front() {
            if message.target_window == window_id {
                mine.push(message);
            } else {
                rest.push_back(message);
            }
        }
        self.pending_messages = rest;
        mine
    }

    pub fn take_requests(&mut self) -> Vec<WindowRequest> {
        self.requests.drain(..).collect()
    }

    /// Register one `BroadcastChannel` (M221); returns its id
    /// (0 = refused past the cap — the binding then keeps a
    /// dead channel that receives nothing, never a fake one).
    pub fn mint_broadcast(&mut self, entry: BroadcastEntry) -> u64 {
        if self.broadcast_channels.len() >= MAX_BROADCAST_CHANNELS {
            // Prune closed entries first; refuse only if the
            // registry is genuinely full of live channels.
            self.broadcast_channels.retain(|_, e| !e.closed);
            if self.broadcast_channels.len() >= MAX_BROADCAST_CHANNELS {
                return 0;
            }
        }
        self.next_bc_id += 1;
        let id = self.next_bc_id;
        self.broadcast_channels.insert(id, entry);
        id
    }

    pub fn close_broadcast(&mut self, id: u64) {
        if let Some(entry) = self.broadcast_channels.get_mut(&id) {
            entry.closed = true;
            entry.queue.clear();
        }
    }

    /// Queue `data` on every OTHER live channel with the same
    /// (context, origin, name) — no echo to the sender,
    /// cross-origin and cross-context isolation by key.
    pub fn post_broadcast(&mut self, from: u64, data: &IdbValue) {
        let Some(sender) = self.broadcast_channels.get(&from) else {
            return;
        };
        if sender.closed {
            return;
        }
        let (context, origin, name) = (
            sender.context_id.clone(),
            sender.origin.clone(),
            sender.name.clone(),
        );
        for (id, entry) in self.broadcast_channels.iter_mut() {
            if *id == from
                || entry.closed
                || entry.context_id != context
                || entry.origin != origin
                || entry.name != name
            {
                continue;
            }
            if entry.queue.len() < MAX_PENDING_WINDOW_MESSAGES {
                entry.queue.push_back((origin.clone(), data.clone()));
            }
        }
    }

    /// Drain queued messages for channels owned by `host_id`
    /// (the owner realm's tick pump).
    pub fn take_broadcast_for(&mut self, host_id: u64) -> Vec<(u64, String, IdbValue)> {
        let mut out = Vec::new();
        for (id, entry) in self.broadcast_channels.iter_mut() {
            if entry.owner_host != host_id {
                continue;
            }
            if entry.closed {
                entry.queue.clear();
                continue;
            }
            while let Some((origin, data)) = entry.queue.pop_front() {
                out.push((*id, origin, data));
            }
        }
        out
    }
}

/// Cap on registered `BroadcastChannel` objects engine-wide.
pub const MAX_BROADCAST_CHANNELS: usize = 1024;

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, context: Option<&str>) -> WindowEntry {
        WindowEntry {
            tab_id: None,
            context_id: context.map(str::to_string),
            name: name.to_string(),
            url: "about:blank".to_string(),
            origin: "null".to_string(),
            closed: false,
            opener: None,
        }
    }

    #[test]
    fn mint_bind_close_lifecycle() {
        let mut reg = WindowRegistry::new();
        let id = reg.mint(entry("pop", Some("default")));
        assert_eq!(id, 1);
        assert_eq!(reg.id_of_tab(7), None);
        reg.bind_tab(id, 7);
        assert_eq!(reg.id_of_tab(7), Some(id));
        reg.mark_tab_closed(7);
        assert!(reg.get(id).unwrap().closed);
        assert_eq!(reg.id_of_tab(7), None);
        // A closed entry never resolves as a named target.
        assert_eq!(reg.find_named(Some("default"), "pop"), None);
    }

    #[test]
    fn named_lookup_is_context_scoped() {
        let mut reg = WindowRegistry::new();
        let a = reg.mint(entry("x", Some("default")));
        let _b = reg.mint(entry("x", Some("ctx-1")));
        assert_eq!(reg.find_named(Some("default"), "x"), Some(a));
        assert_eq!(reg.find_named(Some("ctx-2"), "x"), None);
        assert_eq!(reg.find_named(Some("default"), "_blank"), None);
        assert_eq!(reg.find_named(Some("default"), ""), None);
    }

    #[test]
    fn broadcast_same_origin_no_echo_isolation() {
        let mut reg = WindowRegistry::new();
        let mk = |ctx: &str, origin: &str, host: u64| BroadcastEntry {
            context_id: Some(ctx.to_string()),
            origin: origin.to_string(),
            name: "ch".to_string(),
            owner_host: host,
            closed: false,
            queue: VecDeque::new(),
        };
        let a = reg.mint_broadcast(mk("default", "http://a", 1));
        let b = reg.mint_broadcast(mk("default", "http://a", 2));
        let cross = reg.mint_broadcast(mk("default", "http://b", 3));
        let other_ctx = reg.mint_broadcast(mk("ctx-1", "http://a", 4));
        reg.post_broadcast(a, &IdbValue::Null);
        assert_eq!(reg.take_broadcast_for(1).len(), 0, "no echo");
        assert_eq!(reg.take_broadcast_for(2).len(), 1);
        assert_eq!(reg.take_broadcast_for(3).len(), 0, "cross-origin");
        assert_eq!(reg.take_broadcast_for(4).len(), 0, "cross-context");
        reg.close_broadcast(b);
        reg.post_broadcast(a, &IdbValue::Null);
        assert_eq!(reg.take_broadcast_for(2).len(), 0, "closed");
        let _ = (cross, other_ctx);
    }

    #[test]
    fn messages_drain_only_for_target() {
        let mut reg = WindowRegistry::new();
        for target in [1u64, 2, 1] {
            reg.queue_message(TabWindowMessage {
                target_window: target,
                source_window: 9,
                origin: "http://a".to_string(),
                data: IdbValue::Null,
                ports: Vec::new(),
            });
        }
        assert_eq!(reg.take_messages_for(1).len(), 2);
        assert_eq!(reg.take_messages_for(2).len(), 1);
        assert_eq!(reg.take_messages_for(1).len(), 0);
    }
}
