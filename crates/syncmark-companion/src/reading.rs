//! Turning bookmark page events into reading-time stats.
//!
//! **Sessions.** The reader does not press a button on every page. They sync when they sit
//! down (the sync restarts the timer on the current page), read, then click Up through the
//! pages they read until the bookmark shows the page they are leaving on, and sync again. The
//! events of such a session are one long *dwell* on the start page followed by a burst of
//! *flicks* (under [`ReadingPolicy::min_seconds`] each). [`ReadingPolicy::sessions`] joins a
//! dwell and the flicks after it into one [`Session`]: from the dwell's start to the last
//! click, over the pages from the start page up to (not including) the page it ends on. Its
//! time is then spread evenly over those pages. A reader who does press on every page gets a
//! one-page session per page, as before.
//!
//! Only time that ends in a page turn is reading. Time ended by a sync or a slot switch (the
//! wait between the last click and the sync, or the book lying closed until the next session's
//! sync) is dropped.

use serde::{Deserialize, Serialize};
use syncmark_core::{PageEvent, SLOTS};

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

/// One reading session of one slot: see the [module docs](self).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Session {
    pub slot: u8,
    /// Bookmark seconds since boot when it started.
    pub start_s: u32,
    pub duration_s: u32,
    /// The pages read: `first_page..=last_page`.
    pub first_page: u16,
    pub last_page: u16,
}

impl ReadingPolicy {
    /// Group a sync's events (oldest first) into sessions. `current_pages` is each slot's page
    /// now (the status frame): it tells where the newest event of a slot turned to.
    pub fn sessions(&self, events: &[PageEvent], current_pages: &[u16; SLOTS]) -> Vec<Session> {
        let mut sessions = Vec::new();
        // The open session and the page it has turned to so far.
        let mut open: Option<(Session, u16)> = None;
        let close = |open: &mut Option<(Session, u16)>, sessions: &mut Vec<Session>| {
            if let Some((mut session, turned_to)) = open.take() {
                // Ended on a later page: the pages before it were read. Otherwise (one page, or
                // clicked back) the start page alone.
                session.last_page = if turned_to > session.first_page { turned_to - 1 } else { session.first_page };
                sessions.push(session);
            }
        };
        for (i, event) in events.iter().enumerate() {
            let slot = usize::from(event.slot);
            if slot >= SLOTS || event.page == 0 {
                continue;
            }
            // The page this event's time ended on: the slot's next event, or its page now.
            let next_page = events[i + 1..]
                .iter()
                .find(|e| e.slot == event.slot)
                .map_or(current_pages[slot], |e| e.page);
            if next_page == event.page {
                // Ended by a sync or a slot switch, not a page turn: not reading.
                close(&mut open, &mut sessions);
                continue;
            }
            let continues = open.as_ref().is_some_and(|(s, _)| {
                s.slot == event.slot && s.start_s.saturating_add(s.duration_s) == event.start_s
            });
            if event.duration_s >= self.min_seconds {
                close(&mut open, &mut sessions);
                let session = Session {
                    slot: event.slot,
                    start_s: event.start_s,
                    duration_s: event.duration_s,
                    first_page: event.page,
                    last_page: event.page,
                };
                open = Some((session, next_page));
            } else if continues {
                if let Some((session, turned_to)) = open.as_mut() {
                    session.duration_s = session.duration_s.saturating_add(event.duration_s);
                    *turned_to = next_page;
                }
            } else {
                // Clicks with no reading before them (finding the page): not reading.
                close(&mut open, &mut sessions);
            }
        }
        close(&mut open, &mut sessions);
        sessions
    }

    /// A session's time spread evenly over its pages, back to back from its start, each page
    /// capped at [`Self::max_seconds`]. `boot_unix` is when the bookmark's clock read zero.
    pub fn stats(&self, session: &Session, boot_unix: i64, total_pages: u16) -> Vec<PageStat> {
        let pages = u32::from(session.last_page - session.first_page) + 1;
        let (each, extra) = (session.duration_s / pages, session.duration_s % pages);
        let mut start_time = boot_unix + i64::from(session.start_s);
        let mut stats = Vec::new();
        for (i, page) in (session.first_page..=session.last_page).enumerate() {
            // The remainder goes to the first pages, so the total is exact.
            let duration = each + u32::from((i as u32) < extra);
            if duration > 0 {
                stats.push(PageStat {
                    page,
                    start_time,
                    duration_seconds: duration.min(self.max_seconds),
                    total_pages: total_pages.max(page),
                });
            }
            start_time += i64::from(duration);
        }
        stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOT: i64 = 1_800_000_000;

    fn ev(page: u16, start_s: u32, duration_s: u32) -> PageEvent {
        PageEvent { slot: 0, page, start_s, duration_s }
    }

    fn now_on(page: u16) -> [u16; SLOTS] {
        [page, 1, 1, 1]
    }

    /// The bookmark's events for: sync at `t` on `start`, read `read_s`, click Up at `click_s`
    /// intervals to `end`, sync `idle_s` later.
    fn session_events(start: u16, end: u16, t: u32, read_s: u32, click_s: u32, idle_s: u32) -> Vec<PageEvent> {
        let mut events = vec![ev(start, t, read_s)];
        let mut at = t + read_s;
        for page in start + 1..end {
            events.push(ev(page, at, click_s));
            at += click_s;
        }
        events.push(ev(end, at, idle_s));
        events
    }

    #[test]
    fn a_dwell_and_a_click_burst_are_one_session_spread_over_the_pages_read() {
        let p = ReadingPolicy::default();
        // Sync on page 40, read 45 min, click up to 60 (pages 40..=59 read), sync 5 s later.
        let events = session_events(40, 60, 100, 2700, 1, 5);
        let sessions = p.sessions(&events, &now_on(60));
        assert_eq!(
            sessions,
            [Session { slot: 0, start_s: 100, duration_s: 2700 + 19, first_page: 40, last_page: 59 }]
        );
        let stats = p.stats(&sessions[0], BOOT, 300);
        assert_eq!(stats.len(), 20);
        assert_eq!(stats.iter().map(|s| s.duration_seconds).sum::<u32>(), 2719, "the total is exact");
        assert_eq!((stats[0].page, stats[0].start_time, stats[0].duration_seconds), (40, BOOT + 100, 136));
        assert_eq!((stats[19].page, stats[19].duration_seconds), (59, 135));
        assert!(stats.windows(2).all(|w| w[1].start_time == w[0].start_time + i64::from(w[0].duration_seconds)));
    }

    #[test]
    fn time_not_ended_by_a_page_turn_is_not_reading() {
        let p = ReadingPolicy::default();
        // The book lay closed on page 60 overnight; the next session's sync closes that time.
        assert_eq!(p.sessions(&[ev(60, 0, 12 * 3600)], &now_on(60)), []);
        // Read on one page and synced without turning.
        assert_eq!(p.sessions(&[ev(60, 0, 300)], &now_on(60)), []);
    }

    #[test]
    fn a_page_by_page_reader_gets_one_session_per_page() {
        let p = ReadingPolicy::default();
        let events = [ev(10, 0, 60), ev(11, 60, 90), ev(12, 150, 4)];
        let sessions = p.sessions(&events, &now_on(13));
        let pages: Vec<_> = sessions.iter().map(|s| (s.first_page, s.last_page, s.duration_s)).collect();
        assert_eq!(pages, [(10, 10, 60), (11, 11, 90), (12, 12, 4)]);
    }

    #[test]
    fn overshoot_and_back_ends_on_the_last_page() {
        let p = ReadingPolicy::default();
        // Read on 40, click up to 62, back down to 60.
        let mut events = session_events(40, 62, 0, 600, 1, 1);
        events.pop();
        let at = 600 + 21;
        events.extend([ev(62, at, 1), ev(61, at + 1, 1), ev(60, at + 2, 5)]);
        let sessions = p.sessions(&events, &now_on(60));
        assert_eq!(sessions.len(), 1);
        assert_eq!((sessions[0].first_page, sessions[0].last_page), (40, 59));
    }

    #[test]
    fn clicks_before_any_reading_and_slot_switches_split_sessions() {
        let p = ReadingPolicy::default();
        // Clicked from 1 to 3 to find the page (no reading), read 3, turned to 4; slot switch.
        let events = [ev(1, 0, 1), ev(2, 1, 1), ev(3, 2, 120), ev(4, 122, 1), PageEvent { slot: 1, page: 7, start_s: 123, duration_s: 60 }];
        let sessions = p.sessions(&events, &[4, 8, 1, 1]);
        let got: Vec<_> = sessions.iter().map(|s| (s.slot, s.first_page, s.last_page)).collect();
        assert_eq!(got, [(0, 3, 3), (1, 7, 7)]);
    }

    #[test]
    fn caps_each_page_and_keeps_pages_past_the_stated_length() {
        let p = ReadingPolicy::default();
        let overnight = Session { slot: 0, start_s: 0, duration_s: 8 * 3600, first_page: 12, last_page: 12 };
        assert_eq!(p.stats(&overnight, BOOT, 300)[0].duration_seconds, 600);
        let past = Session { slot: 0, start_s: 0, duration_s: 60, first_page: 320, last_page: 320 };
        assert_eq!(p.stats(&past, BOOT, 300)[0].total_pages, 320);
    }
}
