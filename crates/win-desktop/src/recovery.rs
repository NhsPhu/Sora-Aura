use std::time::{Duration, Instant};

use windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW;
use windows_core::w;

/// Default base retry delay (`250 ms`, `architecture.md` §4.3).
pub const DEFAULT_BACKOFF_BASE: Duration = Duration::from_millis(250);
/// Default maximum retry delay (`2 s`, `architecture.md` §4.3).
pub const DEFAULT_BACKOFF_MAX: Duration = Duration::from_secs(2);
/// Default maximum consecutive retry attempts (`5`, `architecture.md` §4.3).
pub const DEFAULT_BACKOFF_MAX_RETRIES: u32 = 5;
/// Default `WM_DISPLAYCHANGE` debounce window (`250 ms`, `architecture.md` §4.3).
pub const DEFAULT_DISPLAY_CHANGE_DEBOUNCE: Duration = Duration::from_millis(250);

/// Bounded exponential backoff scheduler (`250ms -> 500ms -> 1s -> 2s`, max 5 retries)
/// for recovering desktop attachment or DXGI/device resets without infinite spin loops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryBackoff {
    base_delay: Duration,
    max_delay: Duration,
    max_retries: u32,
    attempts: u32,
}

impl Default for RecoveryBackoff {
    fn default() -> Self {
        Self::new(
            DEFAULT_BACKOFF_BASE,
            DEFAULT_BACKOFF_MAX,
            DEFAULT_BACKOFF_MAX_RETRIES,
        )
    }
}

impl RecoveryBackoff {
    pub const fn new(base_delay: Duration, max_delay: Duration, max_retries: u32) -> Self {
        Self {
            base_delay,
            max_delay,
            max_retries,
            attempts: 0,
        }
    }

    /// Advances the retry counter and returns the next wait duration, or `None` once
    /// `max_retries` have been exhausted.
    pub fn next_delay(&mut self) -> Option<Duration> {
        if self.attempts >= self.max_retries {
            return None;
        }
        let shift = self.attempts.min(31);
        let factor = 1u32.checked_shl(shift).unwrap_or(u32::MAX);
        let delay = self
            .base_delay
            .checked_mul(factor)
            .unwrap_or(self.max_delay)
            .min(self.max_delay);
        self.attempts += 1;
        Some(delay)
    }

    /// Resets attempt counter after a successful recovery.
    pub fn reset(&mut self) {
        self.attempts = 0;
    }

    /// Number of retry delays already issued since last reset.
    pub const fn attempts(&self) -> u32 {
        self.attempts
    }

    /// Configured maximum retry count.
    pub const fn max_retries(&self) -> u32 {
        self.max_retries
    }

    /// Returns `true` when all retries have been consumed.
    pub const fn is_exhausted(&self) -> bool {
        self.attempts >= self.max_retries
    }
}

/// Coalesces bursts of `WM_DISPLAYCHANGE` / `WM_DPICHANGED` / window location events into a single
/// trailing execution after a quiet interval (default `250 ms`).
#[derive(Debug, Clone)]
pub struct DebounceTracker {
    window: Duration,
    deadline: Option<Instant>,
}

impl Default for DebounceTracker {
    fn default() -> Self {
        Self::for_display_change()
    }
}

impl DebounceTracker {
    pub const fn new(window: Duration) -> Self {
        Self {
            window,
            deadline: None,
        }
    }

    /// Creates a tracker configured for the `250 ms` `WM_DISPLAYCHANGE` debounce window.
    pub const fn for_display_change() -> Self {
        Self::new(DEFAULT_DISPLAY_CHANGE_DEBOUNCE)
    }

    /// Configured debounce quiet window.
    pub const fn window(&self) -> Duration {
        self.window
    }

    /// Records a new event at the current time, pushing the firing deadline forward.
    pub fn trigger(&mut self) {
        self.trigger_at(Instant::now());
    }

    /// Deterministic version of [`Self::trigger`] with an injectable timestamp.
    pub fn trigger_at(&mut self, now: Instant) {
        self.deadline = Some(now + self.window);
    }

    /// Returns `true` (and clears the pending state) if the quiet window has elapsed.
    pub fn poll_ready(&mut self) -> bool {
        self.poll_ready_at(Instant::now())
    }

    /// Deterministic version of [`Self::poll_ready`] with an injectable timestamp.
    pub fn poll_ready_at(&mut self, now: Instant) -> bool {
        if let Some(deadline) = self.deadline
            && now >= deadline
        {
            self.deadline = None;
            return true;
        }
        false
    }

    /// Returns remaining time until the pending debounced action fires, or `None` if idle.
    pub fn remaining(&self) -> Option<Duration> {
        self.remaining_at(Instant::now())
    }

    /// Deterministic version of [`Self::remaining`] with an injectable timestamp.
    pub fn remaining_at(&self, now: Instant) -> Option<Duration> {
        self.deadline
            .map(|deadline| deadline.saturating_duration_since(now))
    }

    /// Returns `true` if an event is currently waiting to fire.
    pub const fn is_pending(&self) -> bool {
        self.deadline.is_some()
    }

    /// Cancels any pending debounced trigger.
    pub fn cancel(&mut self) {
        self.deadline = None;
    }
}

/// Registers the Explorer shell restart broadcast message (`"TaskbarCreated"`).
/// When `explorer.exe` crashes and restarts, Windows broadcasts this message ID to top-level
/// windows so the daemon can re-register its tray icon and re-attach desktop render surfaces.
pub fn register_taskbar_created_message() -> u32 {
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}
