//! When the e-paper panel needs a full refresh instead of a partial one.
//!
//! The panel maker (GDEY0154D67 spec v1.2; the Waveshare 1.54" V2 module uses the same SSD1681
//! panel) asks for a full refresh after [`PARTIALS_BEFORE_FULL`] consecutive partial updates
//! (note under section 7-2) and at least once every [`FULL_REFRESH_MAX_AGE_S`] (precaution 5,
//! against image sticking). The owner chose to refresh exactly that often and no more.

/// Partial updates allowed between two full refreshes.
pub const PARTIALS_BEFORE_FULL: u8 = 5;
/// Longest time the panel may go without a full refresh, in seconds.
pub const FULL_REFRESH_MAX_AGE_S: u32 = 24 * 3600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refresh {
    /// Flashing full update: clears ghosting.
    Full,
    /// Fast partial update.
    Partial,
}

/// Counts updates and picks the refresh kind. Times are the bookmark clock (seconds).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RefreshPolicy {
    partials: u8,
    /// `None` until the first update, which is full: the panel content is unknown at boot.
    last_full_s: Option<u32>,
}

impl RefreshPolicy {
    pub const fn new() -> Self {
        Self { partials: 0, last_full_s: None }
    }

    /// The kind of the update about to be drawn at `now_s`; records it.
    pub fn next(&mut self, now_s: u32) -> Refresh {
        let full = match self.last_full_s {
            None => true,
            Some(at) => self.partials >= PARTIALS_BEFORE_FULL || now_s.saturating_sub(at) >= FULL_REFRESH_MAX_AGE_S,
        };
        if full {
            self.partials = 0;
            self.last_full_s = Some(now_s);
            Refresh::Full
        } else {
            self.partials += 1;
            Refresh::Partial
        }
    }

    /// When the panel must get a full refresh even if nothing changed (wake the MCU then and
    /// redraw the same screen). `None` before the first update.
    pub fn full_due_at(&self) -> Option<u32> {
        self.last_full_s.map(|at| at.saturating_add(FULL_REFRESH_MAX_AGE_S))
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::vec::Vec;

    use super::*;

    #[test]
    fn first_update_is_full_then_five_partials_between_fulls() {
        let mut p = RefreshPolicy::new();
        let kinds: Vec<Refresh> = (0..13).map(|t| p.next(t)).collect();
        use Refresh::*;
        assert_eq!(kinds, [Full, Partial, Partial, Partial, Partial, Partial, Full, Partial, Partial, Partial, Partial, Partial, Full]);
    }

    #[test]
    fn a_day_without_a_full_refresh_forces_one() {
        let mut p = RefreshPolicy::new();
        assert_eq!(p.next(100), Refresh::Full);
        assert_eq!(p.full_due_at(), Some(100 + FULL_REFRESH_MAX_AGE_S));
        assert_eq!(p.next(200), Refresh::Partial);
        assert_eq!(p.next(100 + FULL_REFRESH_MAX_AGE_S - 1), Refresh::Partial);
        assert_eq!(p.next(100 + FULL_REFRESH_MAX_AGE_S), Refresh::Full);
        assert_eq!(p.full_due_at(), Some(100 + 2 * FULL_REFRESH_MAX_AGE_S));
        assert_eq!(p.next(100 + 2 * FULL_REFRESH_MAX_AGE_S + 1), Refresh::Full, "idle for a day: the daily wake");
    }

    #[test]
    fn nothing_due_before_the_first_update() {
        assert_eq!(RefreshPolicy::new().full_due_at(), None);
    }
}
