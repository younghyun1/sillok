//! Timestamp-based feedback. The window frame subscription ends with the last live transition.

use iced::time::{Duration, Instant};
use sillok_core::client::Ref;

/// Collapse follows successful commit. The primary action never moves while a write is pending.
pub struct Motion {
    pub completing: Option<Ref>,
    pub inspector: bool,
    start: Instant,
    duration: Duration,
    pub progress: f32,
}

impl Motion {
    /// Start from stationary state.
    pub fn idle() -> Self {
        Self {
            completing: None,
            inspector: false,
            start: Instant::now(),
            duration: Duration::ZERO,
            progress: 1.,
        }
    }

    /// Avoid scheduling an animation at all when reduced motion is active.
    pub fn begin(&mut self, key: Option<Ref>, reduced: bool) {
        if reduced {
            *self = Self::idle();
            return;
        }
        self.completing = key;
        self.inspector = key.is_none();
        self.duration = Duration::from_millis(if self.inspector { 160 } else { 220 });
        self.start = Instant::now();
        self.progress = 0.;
    }

    pub fn active(&self) -> bool {
        self.progress < 1.
    }

    /// A monotonic clock keeps sleep and slow frames from extending the transition.
    pub fn step(&mut self, now: Instant) -> bool {
        if !self.active() {
            return false;
        }
        let elapsed = now.saturating_duration_since(self.start);
        self.progress = (elapsed.as_secs_f32() / self.duration.as_secs_f32()).min(1.);
        if !self.active() {
            let completed = self.completing.take().is_some();
            self.inspector = false;
            return completed;
        }
        false
    }

    /// Delay the height change until the check mark has filled.
    pub fn height(&self, key: Ref) -> f32 {
        if self.completing != Some(key) {
            return 1.;
        }
        let t = ((self.progress * 220. - 90.) / 130.).clamp(0., 1.);
        (1. - t).powi(2)
    }
}
