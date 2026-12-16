//! Turning bookmark page events into reading-time stats.

use serde::{Deserialize, Serialize};
use syncmark_core::PageEvent;

/// One page's reading time, in the shape BookOrbit's page-stats upload takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageStat {
    pub page: u16,
    /// Unix seconds.
    pub start_time: i64,
    pub duration_seconds: u32,
    pub total_pages: u16,
}

/// Rules for what counts as reading. Only paper reading is counted, and the only signal is
/// the gap between page turns, so very short gaps are flicking and very long ones are mostly
/// idle time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadingPolicy {
    /// Gaps shorter than this are page flicking, not reading, and are dropped.
    pub min_seconds: u32,
    /// Longer gaps are capped to this (the bookmark was left open, or put down).
    pub max_seconds: u32,
}

impl Default for ReadingPolicy {
    fn default() -> Self {
        Self { min_seconds: 3, max_seconds: 10 * 60 }
    }
}

impl ReadingPolicy {
    /// Place `event` in wall-clock time and apply the policy. `boot_unix` is when the
    /// bookmark's clock read zero.
    pub fn stat(&self, event: &PageEvent, boot_unix: i64, total_pages: u16) -> Option<PageStat> {
        if event.duration_s < self.min_seconds || event.page == 0 {
            return None;
        }
        Some(PageStat {
            page: event.page,
            start_time: boot_unix + i64::from(event.start_s),
            duration_seconds: event.duration_s.min(self.max_seconds),
            total_pages: total_pages.max(event.page),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(page: u16, start_s: u32, duration_s: u32) -> PageEvent {
        PageEvent { slot: 0, page, start_s, duration_s }
    }

    #[test]
    fn anchors_caps_and_drops() {
        let p = ReadingPolicy::default();
        let boot = 1_800_000_000;
        assert_eq!(
            p.stat(&ev(12, 100, 75), boot, 300),
            Some(PageStat { page: 12, start_time: boot + 100, duration_seconds: 75, total_pages: 300 })
        );
        assert_eq!(p.stat(&ev(12, 0, 2), boot, 300), None, "flick");
        assert_eq!(p.stat(&ev(12, 0, 8 * 3600), boot, 300).unwrap().duration_seconds, 600, "left overnight");
        assert_eq!(p.stat(&ev(320, 0, 60), boot, 300).unwrap().total_pages, 320, "page past the stated length");
    }
}
