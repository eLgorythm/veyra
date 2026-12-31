//! `BoaRuntime`: one JavaScript runtime per loaded document.
//!
//! With the `js` feature on this wraps a Boa 0.22 `Context` with the
//! Veyra bindings installed (`bindings::install_globals`). With the
//! feature off the same public API exists as an inert stub: `eval`
//! errors, timers never fire, scripts never run, and event dispatch
//! falls back to the Rust-only walk in `veyra-dom` — so `Engine`
//! needs no `cfg` gates for JS.
//!
//! ## Why logs live in two places
//!
//! Native functions (console, timer callbacks) only ever hold
//! `Rc<RefCell<HostState>>`, so they append to the *staging*
//! buffers in `HostState`. A `&[T]` borrowed out of a `RefCell`
//! cannot be returned from a `&self` method, so every public entry
//! point that can run JS (`eval`, `tick`, `drain_jobs`,
//! `dispatch_event`) drains staging into the plain `Vec`s owned by
//! `BoaRuntime` before returning — `console_logs()` /
//! `script_errors()` then return slices of those owned vecs, which
//! is sound. Nothing observable is ever left in staging between
//! calls.


pub(crate) use std::cell::{Cell, RefCell};
pub(crate) use std::collections::{HashMap, VecDeque};
pub(crate) use std::fmt;
pub(crate) use std::rc::{Rc, Weak};
pub(crate) use std::sync::atomic::{AtomicU64, Ordering};
pub(crate) use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) use crate::indexed_db::IdbValue;
pub(crate) use veyra_core::CredentialsMode;
pub(crate) use veyra_dom::{get_elements_by_tag_name, Document, Node, NodeRef};

#[cfg(feature = "js")]
pub(crate) use boa_engine::builtins::promise::PromiseState;
#[cfg(feature = "js")]
pub(crate) use boa_engine::object::builtins::JsPromise;
#[cfg(feature = "js")]
pub(crate) use boa_engine::object::builtins::JsArray;
#[cfg(feature = "js")]
pub(crate) use boa_engine::property::PropertyKey;
#[cfg(feature = "js")]
pub(crate) use boa_engine::{Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue, Module, Source};


mod boa;
#[cfg(feature = "js")]
mod dispatch;
#[cfg(feature = "js")]
mod eval;
mod state;
mod stub;
#[cfg(all(test, feature = "js"))]
mod tests_a;
#[cfg(all(test, feature = "js"))]
mod tests_b;
mod types;

pub use boa::*;
pub use state::*;
pub use types::*;
#[cfg(feature = "js")]
pub(crate) use boa::{boa_error_to_js, parse_boa_error_position};
pub(crate) use state::HostState;
#[cfg(feature = "js")]
pub(crate) use state::{
    mark_user_activation, remote_value_json, IdleCallback, LockRequest, PerfEntry,
    PerfObserverState,
};
pub(crate) use types::{
    delete_selection_or_char, move_caret, replace_selection, AbortSignalState, InlineHandlerState,
    InputState, ListenerEntry, MediaState, OutputState, TextCueState, TextTrackState, Timer,
    TimerKind, MAX_BLOB_URLS, MAX_BLOB_URL_BYTES, MAX_CLIPBOARD_BYTES,
    MAX_PENDING_HISTORY_ACTIONS, MAX_PENDING_NAVIGATIONS, SERIALIZE_MAX_DEPTH, SERIALIZE_MAX_NODES,
};
