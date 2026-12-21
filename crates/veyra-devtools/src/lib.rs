//! Veyra DevTools: a CDP-compatible automation server (M21).
//!
//! The server speaks the Chrome DevTools Protocol over WebSocket
//! on `127.0.0.1` (loopback only, opt-in) so Playwright (the
//! Fase 3 client gate) can drive Veyra Core: open pages,
//! navigate, evaluate JS, screenshot. See
//! `docs/DEVTOOLS_EVALUATION.md` for the design, the handshake
//! log and the method coverage table. Only the four domains of
//! the M21 exit criteria are implemented (Browser, Target, Page,
//! Runtime) — everything else answers `-32601 Method not found`,
//! never a fake success.

pub mod actor;
pub mod protocol;
pub mod server;

pub use actor::{
    Consumer, EngineActor, EvaluateOutcome, NavigateReply, PauseDecision, PauseMatcher,
    PauseMatcherRegistry, PauseQuery, PauseSide, TargetEvent,
};
pub use protocol::{
    CdpError, CdpEvent, CdpRequest, CdpResponse, ListEntry, TargetInfo, VersionInfo,
    INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, PARSE_ERROR, PROTOCOL_VERSION,
};
pub use server::{DevToolsServer, ServerError, SharedStart};
