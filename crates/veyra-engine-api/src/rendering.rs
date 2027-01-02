//! M273 HRO Fase 1: per-context rendering policy.
//! Opt-in only; default `Normal` preserves existing behaviour.
//! `Headless` labels current headless behaviour (no change yet);
//! `HeadlessLite` defers layout before JS entry points and forces
//! it on geometry reads (Fase 2 hook-force).
use std::cell::Cell;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenderingMode {
    #[default]
    Normal,
    Headless,
    HeadlessLite,
}

impl RenderingMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "normal" => Ok(Self::Normal),
            "headless" => Ok(Self::Headless),
            "headless-lite" => Ok(Self::HeadlessLite),
            other => Err(format!("unknown rendering mode: {other}")),
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Headless => "headless",
            Self::HeadlessLite => "headless-lite",
        }
    }
    pub fn is_lite(self) -> bool {
        matches!(self, Self::HeadlessLite)
    }
}

/// Shared per-context counters + lite flag, captured by the
/// layout hook closure so a mode set after runtime creation
/// is still observed, and forced flushes are counted where
/// they happen (inside Boa callbacks).
#[derive(Default)]
pub(crate) struct RenderingShared {
    pub lite: Cell<bool>,
    pub deferred: Cell<u64>,
    /// Forced by geometry read inside JS (hook-force).
    pub forced: Cell<u64>,
    /// Forced by explicit visual output (screenshot/print).
    pub forced_output: Cell<u64>,
    pub paint_exec: Cell<u64>,
    pub paint_skipped: Cell<u64>,
    pub composite_exec: Cell<u64>,
    pub composite_skipped: Cell<u64>,
    /// Wall time inside layout/paint/composite seams (ns).
    pub cpu_ns: Cell<u64>,
}

impl RenderingShared {
    pub fn bump(cell: &Cell<u64>) { cell.set(cell.get() + 1); }
    pub fn add_cpu(&self, d: std::time::Duration) {
        self.cpu_ns.set(self.cpu_ns.get() + d.as_nanos() as u64);
    }
}

pub(crate) type RenderingSharedRc = Rc<RenderingShared>;
