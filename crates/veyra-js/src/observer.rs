//! `MutationObserver` registry (M23): the Rust-side record queue.
//!
//! This module is Boa-free on purpose: the record types, the
//! observer registry and the merge / transient rules are plain Rust
//! over `veyra-dom` nodes, so the no-`js` stub build keeps the same
//! `HostState` shape. The Boa-facing half (constructor, record → JS
//! objects, delivery job) lives in `bindings.rs`.
//!
//! Rules implemented (DOM Standard, "queue a mutation record" +
//! "notify mutation observers", as applicable to Veyra):
//!
//! * One record per observer per mutation, merged per checkpoint:
//!   childList records on the same target accumulate `addedNodes` /
//!   `removedNodes` and take the newest `previousSibling` /
//!   `nextSibling`; attributes records on the same target + name and
//!   characterData records on the same target keep the FIRST
//!   `oldValue`.
//! * Transient observations: a node removed from an observed subtree
//!   stays observed (with the matching registration's options) until
//!   the observer's records are delivered. `takeRecords()` empties
//!   the queue but keeps transients (spec: they are removed on
//!   notify); `disconnect()` clears everything.
//! * Delivery is scheduled (a `GenericJob`, see `bindings.rs`) when
//!   a record is queued for an observer with no delivery pending.
//!   The job itself never returns `Err` — a throwing callback is
//!   recorded as a script error and other observers still deliver
//!   (Boa's `run_jobs` bails on the first job error, so a job that
//!   propagates a callback throw would starve the queue).
//! * Simplification, documented: when several registrations of one
//!   observer match a mutation, the FIRST (in observation order)
//!   decides `oldValue` / filter handling, and each matching
//!   registration spawns a transient entry for removed nodes
//!   (deduped). Single-registration behaviour — the only case the
//!   tests and the Playwright/Puppeteer clients exercise — is
//!   exact.

use std::collections::BTreeMap;
use std::rc::Rc;

use veyra_dom::{parent_node, NodeRef};

/// The kind of a queued mutation record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MutationKind {
    ChildList,
    Attributes,
    CharacterData,
}

/// One queued mutation record (Rust side; converted to a plain JS
/// object by `bindings::mutation_record_to_js` at delivery).
#[derive(Debug, Clone)]
pub(crate) struct MutationRecord {
    pub kind: MutationKind,
    pub target: NodeRef,
    pub added: Vec<NodeRef>,
    pub removed: Vec<NodeRef>,
    pub previous_sibling: Option<NodeRef>,
    pub next_sibling: Option<NodeRef>,
    /// Attribute name (attributes records only). Always the stored
    /// (lower-cased) name.
    pub attribute_name: Option<String>,
    /// The first old value in the checkpoint (`None` = JS `null`:
    /// no old-value option, or the attribute / text was new).
    pub old_value: Option<String>,
}

/// Options of one `observe()` registration.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ObserverOptions {
    pub child_list: bool,
    pub attributes: bool,
    pub character_data: bool,
    pub subtree: bool,
    pub attribute_old_value: bool,
    pub character_data_old_value: bool,
    /// Lower-cased attribute names; `None` = no filter. Ignored
    /// unless `attributes` is true.
    pub attribute_filter: Option<Vec<String>>,
}

impl Default for ObserverOptions {
    fn default() -> Self {
        ObserverOptions {
            child_list: false,
            attributes: false,
            character_data: false,
            subtree: false,
            attribute_old_value: false,
            character_data_old_value: false,
            attribute_filter: None,
        }
    }
}

/// Rust state of one `MutationObserver` (see `HostState::observers`).
#[derive(Debug)]
pub(crate) struct ObserverState {
    /// Ref id of the callback in `__veyra_refs` (`__cb_<id>`).
    pub callback_ref: u64,
    /// (target, options) in observation order. Re-observing the
    /// same target replaces its options.
    pub observed: Vec<(NodeRef, ObserverOptions)>,
    /// Transiently observed nodes (removed from an observed
    /// subtree, watched until delivery).
    pub transient: Vec<(NodeRef, ObserverOptions)>,
    /// Pending records, in queue order.
    pub records: Vec<MutationRecord>,
    /// A delivery job is enqueued and not yet run.
    pub delivery_scheduled: bool,
}

/// A raw DOM mutation, as reported by the binding call sites
/// (exactly the §2 sources of `M23_PLAN.md`). `Clone` (M111 §2.9):
/// `record_dom_mutation` appends a clone to the shared mutation
/// log while the original goes to the mutating runtime's observers.
#[derive(Debug, Clone)]
pub(crate) enum MutationEvent {
    ChildList {
        target: NodeRef,
        added: Vec<NodeRef>,
        removed: Vec<NodeRef>,
        previous_sibling: Option<NodeRef>,
        next_sibling: Option<NodeRef>,
    },
    Attributes {
        target: NodeRef,
        /// Stored (lower-cased) attribute name.
        name: String,
        /// Value before the change (`None` = attribute is new).
        old_value: Option<String>,
    },
    CharacterData {
        target: NodeRef,
        /// Data before the change.
        old_value: Option<String>,
    },
}

impl MutationEvent {
    fn kind(&self) -> MutationKind {
        match self {
            MutationEvent::ChildList { .. } => MutationKind::ChildList,
            MutationEvent::Attributes { .. } => MutationKind::Attributes,
            MutationEvent::CharacterData { .. } => MutationKind::CharacterData,
        }
    }

    fn target(&self) -> &NodeRef {
        match self {
            MutationEvent::ChildList { target, .. }
            | MutationEvent::Attributes { target, .. }
            | MutationEvent::CharacterData { target, .. } => target,
        }
    }

    fn attribute_name(&self) -> Option<&str> {
        match self {
            MutationEvent::Attributes { name, .. } => Some(name.as_str()),
            _ => None,
        }
    }
}

/// Create an observer for the callback stored under `callback_ref`;
/// returns the observer id.
pub(crate) fn register_observer(
    state: &std::cell::RefCell<crate::runtime::HostState>,
    callback_ref: u64,
) -> u64 {
    let mut borrowed = state.borrow_mut();
    let id = borrowed.next_observer_id;
    borrowed.next_observer_id += 1;
    borrowed.observers.insert(
        id,
        ObserverState {
            callback_ref,
            observed: Vec::new(),
            transient: Vec::new(),
            records: Vec::new(),
            delivery_scheduled: false,
        },
    );
    id
}

/// `observe(target, options)`: replace any previous registration
/// for the same target (spec). Unknown ids are ignored (the JS
/// object always carries a registered id).
pub(crate) fn observe_target(
    state: &std::cell::RefCell<crate::runtime::HostState>,
    id: u64,
    target: &NodeRef,
    options: ObserverOptions,
) {
    let mut borrowed = state.borrow_mut();
    let Some(observer) = borrowed.observers.get_mut(&id) else {
        return;
    };
    observer
        .observed
        .retain(|(node, _)| !Rc::ptr_eq(node, target));
    observer.observed.push((target.clone(), options));
    // M111 §2.9: register this runtime's mutation-log cursor now
    // (at the log's end), so it never misses a mutation made
    // after this registration — its first `tick()` drain starts
    // here instead of at whatever the log length happens to be
    // then. The `host_id` is taken out first: `borrowed` is held
    // across the shared borrow below, and the two `RefCell`s are
    // different cells, so this is sound — but the id must be a
    // plain value, not a borrow into `borrowed`.
    let host_id = borrowed.host_id;
    let shared = borrowed.shared.clone();
    drop(borrowed);
    let mut shared = shared.borrow_mut();
    shared
        .mutation_cursors
        .borrow_mut()
        .entry(host_id)
        .or_insert_with(|| shared.mutation_log.borrow().len());
}

/// `disconnect()`: drop all registrations, transients and pending
/// records; clear a pending delivery (an already-enqueued job
/// becomes a harmless no-op when it runs).
pub(crate) fn disconnect_observer(state: &std::cell::RefCell<crate::runtime::HostState>, id: u64) {
    if let Some(observer) = state.borrow_mut().observers.get_mut(&id) {
        observer.observed.clear();
        observer.transient.clear();
        observer.records.clear();
        observer.delivery_scheduled = false;
    }
}

/// `takeRecords()`: return the pending records and empty the queue;
/// clear a pending delivery. Transients are KEPT (spec removes them
/// on notify, not on take).
pub(crate) fn take_records(
    state: &std::cell::RefCell<crate::runtime::HostState>,
    id: u64,
) -> Vec<MutationRecord> {
    let mut borrowed = state.borrow_mut();
    let Some(observer) = borrowed.observers.get_mut(&id) else {
        return Vec::new();
    };
    observer.delivery_scheduled = false;
    std::mem::take(&mut observer.records)
}

/// Take the pending records for delivery: empties the queue, clears
/// the pending-delivery flag AND the transient observations, and
/// returns `(records, callback_ref_id)`. Returns `None` for an
/// unknown id.
pub(crate) fn take_pending_for_delivery(
    state: &std::cell::RefCell<crate::runtime::HostState>,
    id: u64,
) -> Option<(Vec<MutationRecord>, u64)> {
    let mut borrowed = state.borrow_mut();
    let observer = borrowed.observers.get_mut(&id)?;
    observer.delivery_scheduled = false;
    observer.transient.clear();
    let records = std::mem::take(&mut observer.records);
    Some((records, observer.callback_ref))
}

/// Does registration `(node, opts)` observe a mutation of `kind` at
/// `target` (with `attr_name` for attributes records)?
fn registration_matches(
    node: &NodeRef,
    target: &NodeRef,
    opts: &ObserverOptions,
    kind: MutationKind,
    attr_name: Option<&str>,
) -> bool {
    let kind_ok = match kind {
        MutationKind::ChildList => opts.child_list,
        MutationKind::Attributes => opts.attributes,
        MutationKind::CharacterData => opts.character_data,
    };
    if !kind_ok {
        return false;
    }
    if !Rc::ptr_eq(node, target) {
        if !opts.subtree {
            return false;
        }
        // `node` must be an ancestor of `target`.
        let mut cur = parent_node(target);
        let mut found = false;
        while let Some(p) = cur {
            if Rc::ptr_eq(&p, node) {
                found = true;
                break;
            }
            cur = parent_node(&p);
        }
        if !found {
            return false;
        }
    }
    if kind == MutationKind::Attributes {
        if let Some(filter) = &opts.attribute_filter {
            let name = attr_name.unwrap_or("");
            if !filter.iter().any(|f| f == name) {
                return false;
            }
        }
    }
    true
}

/// Merge `new` into `records` per the spec's "queue a mutation
/// record" merging: same kind + target (+ attribute name for
/// attributes) collapses into one record.
fn merge_record(records: &mut Vec<MutationRecord>, new: MutationRecord) {
    for existing in records.iter_mut() {
        if existing.kind != new.kind || !Rc::ptr_eq(&existing.target, &new.target) {
            continue;
        }
        if new.kind == MutationKind::Attributes
            && existing.attribute_name != new.attribute_name
        {
            continue;
        }
        match new.kind {
            MutationKind::ChildList => {
                existing.added.extend(new.added);
                existing.removed.extend(new.removed);
                // The newest siblings win (spec).
                existing.previous_sibling = new.previous_sibling;
                existing.next_sibling = new.next_sibling;
            }
            MutationKind::Attributes | MutationKind::CharacterData => {
                // Keep the FIRST oldValue; nothing else changes.
            }
        }
        return;
    }
    records.push(new);
}

/// Queue `event` for every interested observer. Returns the ids of
/// observers that need a delivery job enqueued (record queued with
/// no delivery pending). Fast path: no observers at all → no work.
/// The caller (`bindings::record_dom_mutation`) enqueues the jobs;
/// this function never touches a JS context.
pub(crate) fn record_mutation(
    state: &std::cell::RefCell<crate::runtime::HostState>,
    event: MutationEvent,
) -> Vec<u64> {
    if state.borrow().observers.is_empty() {
        return Vec::new();
    }
    let kind = event.kind();
    let target = event.target().clone();
    let attr_name = event.attribute_name().map(|s| s.to_string());
    let (added, removed, prev, next) = match &event {
        MutationEvent::ChildList {
            added,
            removed,
            previous_sibling,
            next_sibling,
            ..
        } => (
            added.clone(),
            removed.clone(),
            previous_sibling.clone(),
            next_sibling.clone(),
        ),
        _ => (Vec::new(), Vec::new(), None, None),
    };
    let char_old: Option<String> = match &event {
        MutationEvent::CharacterData { old_value, .. } => old_value.clone(),
        _ => None,
    };

    let mut to_schedule = Vec::new();
    // BTreeMap iteration = ascending observer id: deterministic
    // delivery order.
    let ids: Vec<u64> = state.borrow().observers.keys().copied().collect();
    for id in ids {
        let mut borrowed = state.borrow_mut();
        let Some(observer) = borrowed.observers.get_mut(&id) else {
            continue;
        };
        // All registrations (observed + transient) matching this
        // mutation, in order.
        let matching: Vec<ObserverOptions> = observer
            .observed
            .iter()
            .chain(observer.transient.iter())
            .filter(|(node, opts)| {
                registration_matches(node, &target, opts, kind, attr_name.as_deref())
            })
            .map(|(_, opts)| opts.clone())
            .collect();
        if matching.is_empty() {
            continue;
        }
        let first = &matching[0];
        let old_value = match kind {
            MutationKind::Attributes => {
                if first.attribute_old_value {
                    match &event {
                        MutationEvent::Attributes { old_value, .. } => old_value.clone(),
                        _ => None,
                    }
                } else {
                    None
                }
            }
            MutationKind::CharacterData => {
                if first.character_data_old_value {
                    char_old.clone()
                } else {
                    None
                }
            }
            MutationKind::ChildList => None,
        };
        let attribute_name = match kind {
            MutationKind::Attributes => attr_name.clone(),
            _ => None,
        };
        let record = MutationRecord {
            kind,
            target: target.clone(),
            added: added.clone(),
            removed: removed.clone(),
            previous_sibling: prev.clone(),
            next_sibling: next.clone(),
            attribute_name,
            old_value,
        };
        merge_record(&mut observer.records, record);
        // Transient spawn: every removed node stays observed with
        // each matching registration's options until delivery.
        for node in &removed {
            for opts in &matching {
                if !observer
                    .transient
                    .iter()
                    .any(|(n, o)| Rc::ptr_eq(n, node) && o == opts)
                {
                    observer.transient.push((node.clone(), opts.clone()));
                }
            }
        }
        if !observer.delivery_scheduled {
            observer.delivery_scheduled = true;
            to_schedule.push(id);
        }
    }
    to_schedule
}

/// The observer map type, for `HostState`.
pub(crate) type ObserverMap = BTreeMap<u64, ObserverState>;
