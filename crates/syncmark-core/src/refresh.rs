//! When the e-paper panel needs a full refresh instead of a partial one, and when it needs no
//! update at all.
//!
//! The 1.54" panel maker (GDEY0154D67 spec v1.2; the Waveshare 1.54" V2 module uses the same
//! SSD1681 panel) asks for a full refresh after [`PARTIALS_BEFORE_FULL`] consecutive partial
//! updates (note under section 7-2) and at least once every [`FULL_REFRESH_MAX_AGE_S`]
//! (precaution 5, against image sticking). The owner chose to refresh exactly that often and no
//! more.
//!
//! The 4.26" panel of the Xteink X4 (GDEQ0426T82, SSD1677) has no such note in any source used
//! here. On it a full refresh flashes for ~4 s (measured on an X4) against ~0.75 s for a
//! partial, and a full every 5 updates was the most visible "it refreshes a lot". It uses
//! [`PARTIALS_BEFORE_FULL_426`] and keeps the daily full refresh. 15 is not a datasheet value:
//! it is CrossPoint Reader's default for the same panel (a full refresh every 15 page turns,
//! selectable 1 / 5 / 10 / 15 / 30 / never; `src/CrossPointSettings.h`,
//! `refreshFrequency = REFRESH_15`), and a bookmark's partials change less of the screen than a
//! reader's. Lower it if ghosting shows on the device.
//!
//! [`RefreshPolicy::plan`] also skips updates that would not change a pixel: the firmware
//! renders every view, and a view that differs only in what the screen does not show (the link
//! state behind an unchanged "SYNCING", a battery reading within the same percent) costs nothing.

/// Partial updates allowed between two full refreshes (1.54" SSD1681 panel).
pub const PARTIALS_BEFORE_FULL: u8 = 5;
/// Partial updates allowed between two full refreshes on the X4's 4.26" SSD1677 panel.
pub const PARTIALS_BEFORE_FULL_426: u8 = 15;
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefreshPolicy {
    partials: u8,
    /// Partials allowed before the next update must be full.
    partials_before_full: u8,
    /// `None` until the first update, which is full: the panel content is unknown at boot.
    last_full_s: Option<u32>,
}

impl Default for RefreshPolicy {
    fn default() -> Self {
        Self::new()
    }
}

impl RefreshPolicy {
    /// The 1.54" panel's policy ([`PARTIALS_BEFORE_FULL`]).
    pub const fn new() -> Self {
        Self::with_partials_before_full(PARTIALS_BEFORE_FULL)
    }

    /// A full refresh after `partials` partial updates (and at least daily).
    pub const fn with_partials_before_full(partials: u8) -> Self {
        Self { partials: 0, partials_before_full: partials, last_full_s: None }
    }

    /// True if the next update at `now_s` must be a full refresh.
    pub fn full_due(&self, now_s: u32) -> bool {
        match self.last_full_s {
            None => true,
            Some(at) => self.partials >= self.partials_before_full || now_s.saturating_sub(at) >= FULL_REFRESH_MAX_AGE_S,
        }
    }

    /// The kind of the update about to be drawn at `now_s`; records it.
    pub fn next(&mut self, now_s: u32) -> Refresh {
        if self.full_due(now_s) {
            self.partials = 0;
            self.last_full_s = Some(now_s);
            Refresh::Full
        } else {
            self.partials += 1;
            Refresh::Partial
        }
    }

    /// Like [`Self::next`], for a frame that may equal what the panel shows (`unchanged`):
    /// `None` (draw nothing, count nothing) unless the daily full refresh is due then. A full
    /// refresh owed only to the partial count waits for a frame that changes.
    pub fn plan(&mut self, unchanged: bool, now_s: u32) -> Option<Refresh> {
        let daily_due = self.last_full_s.is_none_or(|at| now_s.saturating_sub(at) >= FULL_REFRESH_MAX_AGE_S);
        if unchanged && !daily_due {
            return None;
        }
        Some(self.next(now_s))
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
    fn the_426_panel_flashes_every_sixteenth_update() {
        let mut p = RefreshPolicy::with_partials_before_full(PARTIALS_BEFORE_FULL_426);
        let fulls: Vec<u32> = (0..40).filter(|&t| p.next(t) == Refresh::Full).collect();
        assert_eq!(fulls, [0, 16, 32]);
    }

    #[test]
    fn unchanged_frames_are_not_drawn_or_counted() {
        let mut p = RefreshPolicy::new();
        assert_eq!(p.plan(true, 0), Some(Refresh::Full), "the first frame is drawn even if it is white");
        assert_eq!(p.plan(true, 1), None);
        for t in 2..7 {
            assert_eq!(p.plan(false, t), Some(Refresh::Partial));
        }
        // Five partials: a full is owed, but only a changed frame pays it.
        assert!(p.full_due(7));
        assert_eq!(p.plan(true, 7), None);
        assert_eq!(p.plan(false, 8), Some(Refresh::Full));
        // The daily full refresh happens even for the same frame.
        assert_eq!(p.plan(true, 8 + FULL_REFRESH_MAX_AGE_S), Some(Refresh::Full));
    }

    #[test]
    fn nothing_due_before_the_first_update() {
        assert_eq!(RefreshPolicy::new().full_due_at(), None);
    }
}
