//! Timezone override for `Emulation.setTimezoneOverride` (M147).
//!
//! Boa's `Date` reads its offset ONLY from
//! `HostHooks::local_timezone_offset_seconds` — the
//! `TimeZoneProvider` seam is Intl/Temporal only, so it cannot
//! move `Date` (verified in vendored
//! `boa_engine-0.22.0/src/builtins/date/utils.rs:682-685`).
//! The override therefore lives here, as a `HostHooks`
//! implementation installed on the `Context` builder.
//!
//! The cell itself (`TimezoneOverride`) is Boa-free and lives
//! in `veyra_core::timezone` — the `BoaRuntime` struct holds
//! it in both the `js` and the stub build; only these hooks
//! are Boa-gated.
//!
//! Scope: `Date` only. Intl/Temporal still use the system
//! zone (the provider seam is untouched) — a documented
//! limitation, recorded in the M147 eval.

use boa_engine::builtins::promise::OperationType;
use boa_engine::context::{DefaultHooks, HostHooks};
use boa_engine::{Context, JsObject};
use veyra_core::timezone::TimezoneOverride;

use crate::rejection_bindings::SharedRejectionTracker;

/// `HostHooks` that answer the override's offset when one is
/// installed, and delegate to Boa's defaults (system local
/// time) otherwise.
pub struct VeyraHostHooks {
    timezone: TimezoneOverride,
    /// M194: sink for `promise_rejection_tracker`.
    rejections: SharedRejectionTracker,
}

impl VeyraHostHooks {
    pub fn new(timezone: TimezoneOverride, rejections: SharedRejectionTracker) -> Self {
        Self {
            timezone,
            rejections,
        }
    }
}

impl HostHooks for VeyraHostHooks {
    /// M194: queue only — the event fires at the tick task
    /// pump (`rejection_bindings::dispatch_rejection_events`),
    /// never synchronously inside promise machinery.
    fn promise_rejection_tracker(
        &self,
        promise: &JsObject<boa_engine::builtins::promise::Promise>,
        operation: OperationType,
        _context: &mut Context,
    ) {
        let promise: JsObject = promise.clone().upcast();
        self.rejections.borrow_mut().track(&promise, operation);
    }

    fn local_timezone_offset_seconds(&self, unix_time_seconds: i64) -> i32 {
        if let Some(zone) = self.timezone.borrow().as_ref() {
            zone.offset_at(unix_time_seconds)
        } else {
            DefaultHooks.local_timezone_offset_seconds(unix_time_seconds)
        }
    }
}
