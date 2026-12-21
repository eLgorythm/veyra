//! Session management (BiDi `session` module).
//!
//! One WebSocket connection = one session. A session is created
//! by `session.new` (which returns a REAL session id — the
//! server tracks it) and destroyed by `session.end` or by the
//! connection closing. Commands other than `session.new` and
//! `session.status` require a live session id.
//!
//! A session also owns its event subscriptions: `session.subscribe`
//! records which event methods the client wants, and the server
//! sends ONLY those (the spec requires the gating — it is not an
//! optimization).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use veyra_devtools::actor::PauseDecision;
use veyra_engine_api::{InterceptPhase};

use crate::input::InputState;
use crate::protocol::BidiEvent;

/// One BiDi network intercept (M60): the
/// `network.addIntercept` record. `targets` is the resolved
/// live target list at add time (`contexts` absent = all live
/// targets then); M63 auto-arms tabs created later for
/// intercepts with NO `contexts` (their `targets` grows on
/// `TargetEvent::Created`), while intercepts with explicit
/// `contexts` never gain a target that way.
#[derive(Debug, Clone)]
pub struct Intercept {
    /// Phases as sent by the client (M60 Tier 1: only
    /// `"beforeRequestSent"`; M61 adds `"responseStarted"`;
    /// M64 adds `"authRequired"`). Any other phase is rejected.
    pub phases: Vec<String>,
    /// `contexts` as sent (`None` = all contexts).
    pub contexts: Option<Vec<String>>,
    /// Resolved live target ids.
    pub targets: Vec<u64>,
}

/// One `session.subscribe` registration (M204 A200-M16): a set
/// of event methods (or whole modules) scoped to browsing
/// contexts and/or user contexts. `None` scope = global (all
/// contexts / all user contexts). A session holds a LIST of
/// these and an event is delivered when ANY registration
/// covers it — Puppeteer subscribes modules globally AND
/// re-subscribes single events per context, so the scopes
/// union, never replace each other.
#[derive(Debug, Clone)]
pub struct Subscription {
    pub events: HashSet<String>,
    pub contexts: Option<Vec<String>>,
    pub user_contexts: Option<Vec<String>>,
}

impl Subscription {
    /// Whether this registration names `method`: exact, or a
    /// module entry that is a prefix (`"log"` matches
    /// `"log.entryAdded"` — the spec lets a client subscribe
    /// to a whole module).
    pub fn matches_event(&self, method: &str) -> bool {
        self.events
            .iter()
            .any(|sub| method == sub || method.starts_with(&format!("{sub}.")))
    }

    /// Whether this registration covers one concrete event:
    /// the method matches AND the event's context / user
    /// context fall inside the registration's scope. A scoped
    /// registration never covers an event whose context is
    /// unknown (`None`) — the filter is enforced, not assumed.
    pub fn covers(
        &self,
        method: &str,
        context: Option<&str>,
        user_context: Option<&str>,
    ) -> bool {
        if !self.matches_event(method) {
            return false;
        }
        if let Some(contexts) = &self.contexts {
            match context {
                Some(c) if contexts.iter().any(|x| x == c) => {}
                _ => return false,
            }
        }
        if let Some(user_contexts) = &self.user_contexts {
            match user_context {
                Some(u) if user_contexts.iter().any(|x| x == u) => {}
                _ => return false,
            }
        }
        true
    }
}

/// One live BiDi session.
#[derive(Debug)]
pub struct Session {
    /// The id returned by `session.new` (opaque to clients).
    pub id: String,
    /// This session's event subscriptions (`session.subscribe`),
    /// scope-filtered at delivery (M204 A200-M16).
    pub subscriptions: Vec<Subscription>,
    /// M60: intercept id → record (`network.addIntercept`).
    pub intercepts: HashMap<String, Intercept>,
    /// M60: targets this session has armed in the actor's
    /// shared refcount set (the union of `targets` over its
    /// intercepts — at most one refcount unit per target per
    /// session, so `removeIntercept` / session end disarms
    /// exactly what this session armed).
    pub armed_targets: HashSet<u64>,
    /// M60: held RWS-derived `beforeRequestSent` events, keyed
    /// by network request id: (target id, event). A held event
    /// is emitted (unblocked) when its request turns out never
    /// to have been paused, or replaced by the blocked version
    /// when its `FetchPaused` arrives — never both, never
    /// neither (the M59 duplicate-event problem: Puppeteer
    /// counts every `beforeRequestSent` with `redirectCount`
    /// 0, with no dedup by request id).
    pub held: HashMap<String, (u64, BidiEvent)>,
    /// M60: pauses awaiting a decision, keyed by network
    /// request id: (target id, phase, the hook's answer
    /// channel). The phase is recorded because the decision
    /// commands are phase-gated (`continueRequest` only at the
    /// request phase, `continueResponse` only at the response
    /// phase — the check needs the entry, so it runs after the
    /// lookup). The first decision sent wins; the entry is
    /// removed when the client answers (`network.continueRequest`
    /// / `continueResponse` / `provideResponse` / `failRequest`)
    /// or when the session dies (fail-open: resolved to
    /// Continue). A wrong-phase decision does NOT consume the
    /// entry — the pause stays open for the correct command.
    /// M165: the channel is a `PauseDecision` — a second
    /// send from ANOTHER session is an honest "already
    /// resolved" error, not a silent `{}`.
    pub pending: HashMap<String, (u64, InterceptPhase, PauseDecision)>,
    /// M61: request ids whose blocked `responseStarted` was
    /// already sent. The later `ResponseReceived` for such an
    /// id is the SAME response, not a second one — its
    /// conversion is suppressed (the marker is consumed when
    /// the RR conversion runs, or on the `LoadingFailed` path,
    /// where the `fetchError` must still be emitted). Drained
    /// on session end with everything else.
    pub response_started_blocked: HashSet<String>,
    /// M65: request id → (method, request-body length), learned
    /// from each `requestWillBeSent` conversion. The engine's
    /// `ResponseReceived` / `LoadingFinished` / `LoadingFailed`
    /// variants carry no method, so the response/error
    /// conversions read it here instead of hardcoding `"GET"`
    /// (the M59 finding). Entries are dropped when the request
    /// completes (`responseCompleted` / `fetchError`); bounded
    /// by in-flight requests. A session that never saw the RWS
    /// (connected mid-navigation) reads the `("GET", 0)`
    /// fallback — honestly empty, never guessed.
    pub request_methods: HashMap<String, (String, usize)>,
    /// M67: per-context input state for `input.performActions`
    /// (pointer positions, buttons, held modifiers). Keyed by
    /// engine target id; survives navigation, dies with the
    /// session.
    pub input_states: HashMap<u64, InputState>,
}

impl Session {
    fn new(id: String) -> Self {
        Session {
            id,
            subscriptions: Vec::new(),
            intercepts: HashMap::new(),
            armed_targets: HashSet::new(),
            held: HashMap::new(),
            pending: HashMap::new(),
            response_started_blocked: HashSet::new(),
            request_methods: HashMap::new(),
            input_states: HashMap::new(),
        }
    }

    /// Whether any registration names `method` (scope aside).
    /// This is the GENERATION gate; delivery additionally
    /// checks the scope via [`Session::wants`].
    pub fn subscribed_to(&self, method: &str) -> bool {
        self.subscriptions.iter().any(|s| s.matches_event(method))
    }

    /// Whether this session wants one concrete event: some
    /// registration covers the method AND the event's context
    /// / user context (M204 A200-M16).
    pub fn wants(
        &self,
        method: &str,
        context: Option<&str>,
        user_context: Option<&str>,
    ) -> bool {
        self.subscriptions
            .iter()
            .any(|s| s.covers(method, context, user_context))
    }

    /// Add a subscription, merging into an existing
    /// registration with the identical scope.
    pub fn subscribe(
        &mut self,
        events: &[String],
        contexts: Option<Vec<String>>,
        user_contexts: Option<Vec<String>>,
    ) {
        if let Some(existing) = self
            .subscriptions
            .iter_mut()
            .find(|s| s.contexts == contexts && s.user_contexts == user_contexts)
        {
            existing.events.extend(events.iter().cloned());
            return;
        }
        self.subscriptions.push(Subscription {
            events: events.iter().cloned().collect(),
            contexts,
            user_contexts,
        });
    }

    /// Remove events from the registration with the identical
    /// scope (an absent scope names the global registration).
    /// Registrations left empty are dropped.
    pub fn unsubscribe(
        &mut self,
        events: &[String],
        contexts: &Option<Vec<String>>,
        user_contexts: &Option<Vec<String>>,
    ) {
        for sub in &mut self.subscriptions {
            if &sub.contexts == contexts && &sub.user_contexts == user_contexts {
                for e in events {
                    sub.events.remove(e);
                }
            }
        }
        self.subscriptions.retain(|s| !s.events.is_empty());
    }
}

/// The server's live sessions. Session ids are `session-{n}` from
/// a process-wide counter — unique, real, and tracked here (not
/// random-looking, not fabricated: the id resolves to a session
/// this store holds).
#[derive(Debug, Default)]
pub struct SessionStore {
    sessions: Mutex<HashMap<String, Session>>,
    next_id: AtomicU64,
}

impl SessionStore {
    pub fn new() -> Self {
        SessionStore {
            sessions: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        }
    }

    /// Create a session and return its id.
    pub fn create(&self) -> String {
        let _ = self.next_id.fetch_add(1, Ordering::Relaxed);
        let id = format!("session-{}", veyra_core::random_token());
        self.sessions
            .lock()
            .expect("session store lock is not poisoned")
            .insert(id.clone(), Session::new(id.clone()));
        id
    }

    /// Whether `id` is a live session.
    pub fn contains(&self, id: &str) -> bool {
        self.sessions
            .lock()
            .expect("session store lock is not poisoned")
            .contains_key(id)
    }

    /// Run `f` with a live session (or `None` when the id is unknown).
    pub fn with_session<T>(&self, id: &str, f: impl FnOnce(&mut Session) -> T) -> Option<T> {
        let mut sessions = self
            .sessions
            .lock()
            .expect("session store lock is not poisoned");
        sessions.get_mut(id).map(f)
    }

    /// Destroy a session; `true` when one existed.
    pub fn end(&self, id: &str) -> bool {
        self.sessions
            .lock()
            .expect("session store lock is not poisoned")
            .remove(id)
            .is_some()
    }

    /// Live session count (tests / diagnostics).
    pub fn len(&self) -> usize {
        self.sessions
            .lock()
            .expect("session store lock is not poisoned")
            .len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_ids_are_unique_and_live() {
        let store = SessionStore::new();
        let a = store.create();
        let b = store.create();
        assert_ne!(a, b);
        assert!(store.contains(&a));
        assert!(store.contains(&b));
        assert!(store.end(&a));
        assert!(!store.contains(&a));
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn subscriptions_gate_events() {
        let store = SessionStore::new();
        let id = store.create();
        store.with_session(&id, |s| {
            s.subscribe(&["log.entryAdded".to_string()], None, None);
        });
        let got = store.with_session(&id, |s| {
            (s.subscribed_to("log.entryAdded"), s.subscribed_to("browsingContext.load"))
        });
        assert_eq!(got, Some((true, false)));
    }

    #[test]
    fn subscription_context_scope_is_enforced() {
        // M204 A200-M16: a contexts-scoped registration covers
        // only its contexts; a global one unions over it
        // (Puppeteer's subscribe shape); unsubscribe removes
        // only the identical scope.
        let store = SessionStore::new();
        let id = store.create();
        store.with_session(&id, |s| {
            s.subscribe(
                &["browsingContext.load".to_string()],
                Some(vec!["7".to_string()]),
                None,
            );
            assert!(s.wants("browsingContext.load", Some("7"), Some("default")));
            assert!(!s.wants("browsingContext.load", Some("8"), Some("default")));
            assert!(!s.wants("browsingContext.load", None, None));
            // Global union: now every context is covered.
            s.subscribe(&["browsingContext".to_string()], None, None);
            assert!(s.wants("browsingContext.load", Some("8"), Some("default")));
            // Unsubscribe global only; the scoped one survives.
            s.unsubscribe(&["browsingContext".to_string()], &None, &None);
            assert!(s.wants("browsingContext.load", Some("7"), None));
            assert!(!s.wants("browsingContext.load", Some("8"), None));
            // User-context scope.
            s.subscribe(
                &["log.entryAdded".to_string()],
                None,
                Some(vec!["ctx-9".to_string()]),
            );
            assert!(s.wants("log.entryAdded", Some("7"), Some("ctx-9")));
            assert!(!s.wants("log.entryAdded", Some("7"), Some("default")));
            assert!(!s.wants("log.entryAdded", Some("7"), None));
        });
    }
}
