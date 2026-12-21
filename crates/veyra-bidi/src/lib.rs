//! Veyra BiDi: a WebDriver BiDi (W3C) automation server (M22).
//!
//! The server speaks WebDriver BiDi over WebSocket on `127.0.0.1`
//! (loopback only, opt-in) so Puppeteer (the Fase 3 client gate)
//! and — if Fase 0 finds a way to attach it — Playwright can
//! drive Veyra Core: open pages, navigate, evaluate JS,
//! screenshot. See `docs/BIDI_EVALUATION.md` for the design, the
//! handshake log and the method coverage table. Only the modules
//! of the M22 exit criteria are implemented — everything else
//! answers `unknown method`, never a fake success.
//!
//! CDP (M21, crate `veyra-devtools`) is FROZEN: this crate
//! reuses only its `EngineActor` (the protocol-agnostic engine
//! facade), never its server or dispatch.

pub mod dispatch;
pub mod input;
pub mod protocol;
pub mod server;
pub mod session;

pub use protocol::{BidiError, BidiEvent, BidiRequest};
pub use server::{BidiServer, ServerError};
pub use session::{Session, SessionStore};
