//! The bookmark clock: seconds that keep counting across resets.
//!
//! The RTC restarts at zero on every boot, so the bookmark's seconds are
//! `clock_floor + seconds since boot`, where `clock_floor` is the latest time the restored
//! bookmark has recorded (`Bookmark::clock_floor`). Saved events keep their order and spacing.

use core::sync::atomic::{AtomicU32, Ordering};

use embassy_time::{Duration, Instant};

static FLOOR_S: AtomicU32 = AtomicU32::new(0);

/// Set once at boot, after restoring the bookmark from flash.
pub fn set_floor(floor_s: u32) {
    FLOOR_S.store(floor_s, Ordering::Relaxed);
}

/// The bookmark clock in seconds.
pub fn now_s() -> u32 {
    FLOOR_S.load(Ordering::Relaxed).saturating_add(Instant::now().as_secs() as u32)
}

/// Milliseconds since boot, for button timing.
pub fn now_ms() -> u64 {
    Instant::now().as_millis()
}

/// The `Instant` at which the bookmark clock reads `at_s` (now if it already passed).
pub fn instant_at(at_s: u32) -> Instant {
    let since_boot = at_s.saturating_sub(FLOOR_S.load(Ordering::Relaxed));
    Instant::from_secs(u64::from(since_boot)).max(Instant::now())
}

/// Milliseconds since boot as an `Instant`.
pub fn instant_ms(ms: u64) -> Instant {
    Instant::MIN + Duration::from_millis(ms)
}
