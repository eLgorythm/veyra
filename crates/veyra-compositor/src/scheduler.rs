//! Frame scheduling: rate-limit presentation to a frame budget
//! (~60 Hz) without threads, sleeping, or real vsync.
//!
//! The scheduler is driven by explicit `Instant`s supplied by the
//! caller (tests use fixed instants; the CLI uses `Instant::now()`).
//! A frame is due when one was requested and either no frame has
//! ever been presented or the budget has elapsed since the last
//! presentation.

use std::time::{Duration, Instant};

/// Default frame budget: 16_666 µs (~60 Hz).
pub const DEFAULT_FRAME_BUDGET: Duration = Duration::from_micros(16_666);

/// Why a frame was requested. `Vsync` is unused in M5 (no real
/// vsync — the scheduler is driven by explicit instants); it exists
/// so shells can distinguish a vsync-driven request later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameReason {
    Requested,
    Damage,
    Vsync,
    Forced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameScheduler {
    /// Minimum time between presented frames.
    pub frame_budget: Duration,
    pub frames_requested: u64,
    pub frames_presented: u64,
    pub pending: bool,
    last_presented: Option<Instant>,
    last_reason: Option<FrameReason>,
}

impl Default for FrameScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameScheduler {
    pub fn new() -> Self {
        FrameScheduler {
            frame_budget: DEFAULT_FRAME_BUDGET,
            frames_requested: 0,
            frames_presented: 0,
            pending: false,
            last_presented: None,
            last_reason: None,
        }
    }

    pub fn set_frame_budget(&mut self, budget: Duration) {
        self.frame_budget = budget;
    }

    pub fn request_frame(&mut self) {
        self.request_frame_reason(FrameReason::Requested);
    }

    pub fn request_frame_reason(&mut self, reason: FrameReason) {
        self.pending = true;
        self.frames_requested += 1;
        self.last_reason = Some(reason);
    }

    /// Why the currently pending frame was requested, if any.
    pub fn pending_reason(&self) -> Option<FrameReason> {
        if self.pending {
            self.last_reason
        } else {
            None
        }
    }

    /// True when a frame is due: one is pending AND (no frame
    /// presented yet OR `now - last_presented >= budget`). Pure
    /// function of the arguments — no sleeping, no threads.
    pub fn begin_frame(&mut self, now: Instant) -> bool {
        if !self.pending {
            return false;
        }
        match self.last_presented {
            None => true,
            Some(last) => match now.checked_duration_since(last) {
                Some(elapsed) => elapsed >= self.frame_budget,
                // Clock went backwards: never due (and never panic).
                None => false,
            },
        }
    }

    /// Record a presentation at `now` and clear the pending flag.
    pub fn present(&mut self, now: Instant) {
        self.last_presented = Some(now);
        self.pending = false;
        self.frames_presented += 1;
    }

    /// (requested, presented).
    pub fn stats(&self) -> (u64, u64) {
        (self.frames_requested, self.frames_presented)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t0() -> Instant {
        Instant::now()
    }

    #[test]
    fn no_frame_when_not_requested() {
        let mut s = FrameScheduler::new();
        assert!(!s.begin_frame(t0()));
        assert_eq!(s.stats(), (0, 0));
    }

    #[test]
    fn first_frame_due_immediately_when_requested() {
        let mut s = FrameScheduler::new();
        s.request_frame();
        assert!(s.begin_frame(t0()));
        assert_eq!(s.stats(), (1, 0));
    }

    #[test]
    fn frame_due_only_after_budget() {
        let mut s = FrameScheduler::new();
        let t0 = t0();
        s.request_frame();
        assert!(s.begin_frame(t0));
        s.present(t0);
        assert_eq!(s.stats(), (1, 1));
        // Present clears pending: nothing due.
        assert!(!s.begin_frame(t0));
        // Request again: not due before the budget elapses.
        s.request_frame();
        assert!(!s.begin_frame(t0 + Duration::from_micros(16_665)));
        // Due exactly at the budget.
        assert!(s.begin_frame(t0 + Duration::from_micros(16_666)));
        s.present(t0 + Duration::from_micros(16_666));
        assert_eq!(s.stats(), (2, 2));
    }

    #[test]
    fn present_clears_pending() {
        let mut s = FrameScheduler::new();
        s.request_frame();
        s.present(t0());
        assert!(!s.pending);
        assert!(!s.begin_frame(t0()));
    }

    #[test]
    fn budget_setter_is_honoured() {
        let mut s = FrameScheduler::new();
        s.set_frame_budget(Duration::from_millis(100));
        let t0 = t0();
        s.request_frame();
        s.present(t0);
        s.request_frame();
        assert!(!s.begin_frame(t0 + Duration::from_millis(50)));
        assert!(s.begin_frame(t0 + Duration::from_millis(100)));
    }
}
